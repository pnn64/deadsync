use super::Cut;
use super::{MusicDecodeContext, MusicStream, OutputFormat};
use crate::OutputPlan;
use deadlib_audio_core::{MusicBlockWriter, activate_music_track, stop_music_track};
use deadlib_audio_core::{OutputBackendReady, PlayedMapReader, SfxSender};
use log::{error, info};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

/// Commands for one resolved stream; playback policy belongs to the caller.
#[derive(Debug)]
pub enum StreamCommand {
    PlayMusic {
        decode_options: deadlib_audio_decode::DecodeOptions,
        path: PathBuf,
        cut: Cut,
        looping: bool,
        rate: f32,
        preserve_pitch: bool,
        generation: u64,
    },
    /// Stops the worker after the caller invalidates the shared timeline generation.
    StopMusic,
    SetMusicRate {
        rate: f32,
        generation: u64,
    },
    SetPreservePitch {
        enabled: bool,
        generation: u64,
    },
}

/// Manager-thread owner of the decoder and its recyclable block writer.
pub struct MusicStreamRuntime {
    music_stream: Option<MusicStream>,
    writer: Option<MusicBlockWriter>,
    output: OutputFormat,
    // A completed track can still receive live controls after its writer has
    // been reclaimed. Idle/stopped transports must not publish those controls.
    completed: bool,
}

impl MusicStreamRuntime {
    pub const fn new(writer: MusicBlockWriter, output: OutputFormat) -> Self {
        Self {
            music_stream: None,
            writer: Some(writer),
            output,
            completed: false,
        }
    }

    pub fn handle(&mut self, command: StreamCommand) {
        match command {
            StreamCommand::PlayMusic {
                decode_options,
                path,
                cut,
                looping,
                rate,
                preserve_pitch,
                generation,
            } => self.play(
                path,
                cut,
                looping,
                rate,
                preserve_pitch,
                generation,
                decode_options,
            ),
            StreamCommand::StopMusic => self.stop(),
            StreamCommand::SetMusicRate { rate, generation } => self.set_rate(rate, generation),
            StreamCommand::SetPreservePitch {
                enabled,
                generation,
            } => self.set_preserve_pitch(enabled, generation),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn play(
        &mut self,
        path: PathBuf,
        cut: Cut,
        looping: bool,
        rate: f32,
        preserve_pitch: bool,
        generation: u64,
        decode_options: deadlib_audio_decode::DecodeOptions,
    ) {
        self.stop_decoder();
        activate_music_track();

        let Some(writer) = self.writer.take() else {
            error!("Music decoder writer was lost after a worker panic.");
            stop_music_track();
            return;
        };
        self.music_stream = Some(super::spawn_music_decoder_thread(
            path,
            cut,
            looping,
            rate,
            preserve_pitch,
            writer,
            MusicDecodeContext {
                decode_options,
                output: self.output,
                generation,
            },
        ));
    }

    fn stop(&mut self) {
        self.stop_decoder();
        stop_music_track();
    }

    fn set_rate(&mut self, rate: f32, generation: u64) {
        if let Some(stream) = &self.music_stream {
            stream
                .control
                .rate_bits
                .store(rate.to_bits(), Ordering::Release);
        }
        self.finish_control_update(generation);
    }

    fn set_preserve_pitch(&mut self, enabled: bool, generation: u64) {
        if let Some(stream) = &self.music_stream {
            stream
                .control
                .preserve_pitch
                .store(enabled, Ordering::Release);
        }
        self.finish_control_update(generation);
    }

    fn finish_control_update(&mut self, generation: u64) {
        if let Some(stream) = &self.music_stream {
            let control = &stream.control;
            // Paired with MusicControl::complete. A live worker must observe
            // this command, or this load must observe its terminal handoff.
            control.generation.store(generation, Ordering::SeqCst);
            control.wake.notify();
            if !control.completed.load(Ordering::SeqCst) {
                return;
            }
            // Decoding has ended, but its final readiness store may still be
            // pending. Join before publishing so it cannot overwrite ours.
            self.stop_decoder();
            self.completed = self.writer.is_some();
        }
        if self.completed
            && let Some(writer) = &self.writer
        {
            writer.publish_generation_ready(generation);
        }
    }

    fn stop_decoder(&mut self) {
        self.completed = false;
        if let Some(old) = self.music_stream.take() {
            old.control.stop_signal.store(true, Ordering::Release);
            old.control.wake.notify();
            match old.thread.join() {
                Ok(writer) => self.writer = Some(writer),
                Err(_) => error!("Music decoder thread panicked; its transport writer was lost."),
            }
        }
    }
}

impl Drop for MusicStreamRuntime {
    fn drop(&mut self) {
        self.stop_decoder();
    }
}

/// Output transports returned once the manager has opened the device.
///
/// The application keeps the command sender and sole SFX producer. The manager
/// owns the output session until all command senders have been dropped.
pub struct StreamReady {
    pub command_sender: Sender<StreamCommand>,
    pub backend_ready: OutputBackendReady,
    pub sfx_sender: SfxSender,
    pub played_map: PlayedMapReader,
}

/// Opens output on the manager thread and starts its stream-command queue.
///
/// Returns an error if device startup fails or the manager exits before opening.
pub fn start(output_plan: OutputPlan) -> Result<StreamReady, String> {
    let (command_sender, command_receiver) = channel();
    let (ready_sender, ready_receiver) = channel();
    thread::spawn(move || {
        audio_manager_thread(command_sender, command_receiver, ready_sender, output_plan);
    });
    let ready = ready_receiver
        .recv()
        .map_err(|_| "audio manager thread exited before reporting ready".to_string())??;
    let backend = &ready.backend_ready;
    info!(
        "Audio runtime initialized ({} Hz, {} ch, backend={} req={} fallback={} clock={} quality={} device='{}').",
        backend.device_sample_rate,
        backend.device_channels,
        backend.backend_name,
        backend.requested_output_mode.as_str(),
        backend.fallback_from_native,
        backend.timing_clock,
        backend.timing_quality,
        backend.device_name
    );
    deadlib_audio_core::publish_output_backend_ready(backend.clone());
    Ok(ready)
}

fn audio_manager_thread(
    command_sender: Sender<StreamCommand>,
    command_receiver: Receiver<StreamCommand>,
    ready_sender: Sender<Result<StreamReady, String>>,
    output_plan: OutputPlan,
) {
    let opened = match output_plan.open() {
        Ok(output) => output,
        Err(err) => {
            let _ = ready_sender.send(Err(err));
            return;
        }
    };
    let (_session, ready, sfx_sender, stream_handle) = opened.into_parts();
    let deadlib_audio_core::AudioStreamHandle { writer, played_map } = stream_handle;
    let stream_output = OutputFormat {
        sample_rate_hz: ready.device_sample_rate,
        channels: ready.device_channels,
    };
    if ready_sender
        .send(Ok(StreamReady {
            command_sender,
            backend_ready: ready,
            sfx_sender,
            played_map,
        }))
        .is_err()
    {
        drop(_session);
        drop(writer);
        return;
    }

    let mut music_runtime = MusicStreamRuntime::new(writer, stream_output);
    while let Ok(command) = command_receiver.recv() {
        music_runtime.handle(command);
    }
    // Stop and join the render callback while the recycle consumer still owns
    // the pool. Pooled blocks are then destroyed here on the manager thread.
    drop(_session);
    drop(music_runtime);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::{TerminalWav, control};
    use crate::stream::{MUSIC_CLOCK_TEST_LOCK, music_decoder_thread_loop};
    use deadlib_audio_core::{
        CallbackClockSource, CallbackInfo, MixControls, MusicBlockTiming, OutputBufferMut,
        PlayedMapReader, RenderState, bump_music_map_generation, music_map_generation,
        music_total_frames, music_transport, reset_music_stream_clock_state,
        reset_music_target_gain,
    };
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const HZ: u32 = 48_000;
    const FORMAT: OutputFormat = OutputFormat {
        sample_rate_hz: HZ,
        channels: 2,
    };

    fn callback(renderer: &mut RenderState) -> [i16; 32] {
        let mut output = [123; 32];
        renderer.render(
            OutputBufferMut::I16(&mut output),
            CallbackInfo {
                anchor_nanos: 6_000_000_000 + music_total_frames() * 1_000_000_000 / u64::from(HZ),
                clock: CallbackClockSource::Instant,
            },
            std::iter::empty(),
        );
        output
    }

    fn await_exit(runtime: &MusicStreamRuntime) {
        let worker = &runtime.music_stream.as_ref().unwrap().thread;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !worker.is_finished() && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(worker.is_finished(), "short decoder did not exit");
    }

    fn change(runtime: &mut MusicStreamRuntime, pitch: bool) {
        let generation = bump_music_map_generation();
        runtime.handle(if pitch {
            StreamCommand::SetPreservePitch {
                enabled: true,
                generation,
            }
        } else {
            StreamCommand::SetMusicRate {
                rate: 1.2,
                generation,
            }
        });
    }

    fn assert_old_audio(renderer: &mut RenderState, maps: &mut PlayedMapReader, generation: u64) {
        assert_eq!(callback(renderer), [12_000; 32]);
        let (tag, segment) = maps.pop().unwrap();
        assert_eq!((tag, segment.frames), (generation, 16));
        assert!(maps.pop().is_none());
    }

    fn queued_runtime() -> (MusicStreamRuntime, RenderState, PlayedMapReader, u64) {
        reset_music_stream_clock_state();
        reset_music_target_gain();
        activate_music_track();
        let old = music_map_generation();
        let (mut stream, render) = music_transport(HZ, 2);
        let samples = [12_000; 512];
        for frame in [0, 256] {
            assert_eq!(
                stream.writer.try_push(
                    &samples,
                    MusicBlockTiming {
                        generation: old,
                        music_start_sec: f64::from(frame) / f64::from(HZ),
                        music_sec_per_frame: 1.0 / f64::from(HZ),
                    }
                ),
                samples.len()
            );
        }
        stream.writer.publish_generation_ready(old);
        let renderer = RenderState::new(render, Arc::new(MixControls::new()), 2);
        (
            MusicStreamRuntime::new(stream.writer, FORMAT),
            renderer,
            stream.played_map,
            old,
        )
    }

    #[test]
    fn controls_after_worker_exit_retire_active_and_queued_audio() {
        let _clock = MUSIC_CLOCK_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wav = TerminalWav::new(731, 731);
        for commands in [&[false][..], &[true][..], &[false, true, false, true][..]] {
            reset_music_stream_clock_state();
            reset_music_target_gain();
            let (mut stream, render) = music_transport(HZ, 2);
            let mut renderer = RenderState::new(render, Arc::new(MixControls::new()), 2);
            let mut runtime = MusicStreamRuntime::new(stream.writer, FORMAT);
            let old = bump_music_map_generation();
            runtime.handle(StreamCommand::PlayMusic {
                decode_options: Default::default(),
                path: wav.0.clone(),
                cut: Cut::default(),
                looping: false,
                rate: 1.0,
                preserve_pitch: false,
                generation: old,
            });
            // This establishes actual thread exit, beyond observing readiness.
            await_exit(&runtime);
            assert_old_audio(&mut renderer, &mut stream.played_map, old);
            for &pitch in commands {
                change(&mut runtime, pitch);
            }
            assert_eq!(
                callback(&mut renderer),
                [0; 32],
                "controls after worker exit replayed old music"
            );
            assert!(
                stream.played_map.pop().is_none(),
                "stale source timing survived EOF control"
            );
            runtime.handle(StreamCommand::StopMusic);
        }
    }

    #[test]
    fn pending_control_before_empty_completion_retires_old_audio() {
        let _clock = MUSIC_CLOCK_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wav = TerminalWav::new(32, 32);
        for (pitch, cancelled) in [(false, false), (true, false), (false, true), (true, true)] {
            let (mut runtime, mut renderer, mut maps, old) = queued_runtime();
            assert_old_audio(&mut renderer, &mut maps, old);
            let mut writer = runtime.writer.take().unwrap();
            let control = Arc::new(control(old));
            let worker_control = Arc::clone(&control);
            let path = wav.0.clone();
            let (release, wait) = channel();
            let worker = thread::spawn(move || {
                worker_control.wake.register_current();
                wait.recv().unwrap();
                // The worker still owns old-generation backpressure, but no
                // output block can adopt the command before this cut ends.
                music_decoder_thread_loop(
                    path,
                    Cut {
                        start_sec: 2.0,
                        ..Cut::default()
                    },
                    false,
                    &worker_control,
                    &mut writer,
                    MusicDecodeContext {
                        decode_options: Default::default(),
                        output: FORMAT,
                        generation: old,
                    },
                )
                .unwrap();
                writer
            });
            runtime.music_stream = Some(MusicStream {
                thread: worker,
                control,
            });
            change(&mut runtime, pitch);
            if cancelled {
                runtime
                    .music_stream
                    .as_ref()
                    .unwrap()
                    .control
                    .stop_signal
                    .store(true, Ordering::Release);
            }
            release.send(()).unwrap();
            await_exit(&runtime);
            if cancelled {
                // A cancelled worker must not advance readiness for a command
                // it no longer owns. A replacement will publish its own state.
                assert_old_audio(&mut renderer, &mut maps, old);
            } else {
                assert_eq!(
                    callback(&mut renderer),
                    [0; 32],
                    "pending EOF control never published its empty generation"
                );
                assert!(maps.pop().is_none());
            }
            runtime.handle(StreamCommand::StopMusic);
        }
    }

    #[test]
    fn manager_joins_before_publishing_a_completed_control() {
        let _clock = MUSIC_CLOCK_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut runtime, mut renderer, mut maps, old) = queued_runtime();
        assert_old_audio(&mut renderer, &mut maps, old);
        let writer = runtime.writer.take().unwrap();
        let control = Arc::new(control(old));
        let worker_control = Arc::clone(&control);
        let (captured, snapshot) = channel();
        let (release, wait) = channel();
        let worker = thread::spawn(move || {
            // Hold the final readiness store after its generation snapshot.
            // This models the completion interleaving that requires joining:
            // an older terminal store can otherwise overwrite the command.
            worker_control.completed.store(true, Ordering::SeqCst);
            let cancelled = worker_control.stop_signal.load(Ordering::Acquire);
            let terminal_generation = worker_control.generation.load(Ordering::SeqCst);
            captured.send(()).unwrap();
            wait.recv().unwrap();
            if !cancelled {
                writer.publish_generation_ready(terminal_generation);
            }
            writer
        });
        runtime.music_stream = Some(MusicStream {
            thread: worker,
            control: Arc::clone(&control),
        });
        snapshot.recv_timeout(Duration::from_secs(5)).unwrap();
        let generation = bump_music_map_generation();
        let releaser = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while (control.generation.load(Ordering::SeqCst) != generation
                || !control.stop_signal.load(Ordering::Acquire))
                && Instant::now() < deadline
            {
                thread::yield_now();
            }
            // The runtime sets stop immediately before joining. Holding until
            // that point also rejects publishing the command before the join.
            let observed_handoff = control.generation.load(Ordering::SeqCst) == generation
                && control.stop_signal.load(Ordering::Acquire);
            release.send(()).unwrap();
            observed_handoff
        });
        runtime.handle(StreamCommand::SetMusicRate {
            rate: 1.2,
            generation,
        });
        assert!(
            releaser.join().unwrap(),
            "manager never reclaimed the completed worker"
        );
        // A broken implementation may leave a finished handle unreclaimed;
        // still wait for its held store so rendering cannot race the assertion.
        if runtime.music_stream.is_some() {
            await_exit(&runtime);
        }
        assert_eq!(
            callback(&mut renderer),
            [0; 32],
            "late completion overwrote the new readiness"
        );
        assert!(maps.pop().is_none());
        runtime.handle(StreamCommand::StopMusic);
    }
}
