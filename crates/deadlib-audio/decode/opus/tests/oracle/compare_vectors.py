import argparse
import array
import ctypes
from pathlib import Path
import struct
import subprocess
import tempfile

def load_opus(path):
    lib = ctypes.CDLL(str(path.resolve()))
    lib.opus_get_version_string.restype = ctypes.c_char_p
    lib.opus_decoder_create.argtypes = [ctypes.c_int32, ctypes.c_int, ctypes.POINTER(ctypes.c_int)]
    lib.opus_decoder_create.restype = ctypes.c_void_p
    lib.opus_decoder_destroy.argtypes = [ctypes.c_void_p]
    lib.opus_decoder_ctl.argtypes = [ctypes.c_void_p, ctypes.c_int]
    lib.opus_decode.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int32,
                                ctypes.POINTER(ctypes.c_int16), ctypes.c_int, ctypes.c_int]
    return lib

def packets(path):
    data = path.read_bytes()
    start = 0
    while start < len(data):
        size, declared_range = struct.unpack_from(">II", data, start)
        start += 8
        end = start + size
        if end > len(data):
            raise ValueError(f"{path}: truncated packet")
        yield data[start:end], declared_range
        start = end

def compare(lib, runner, vector, rate, channels, gain, output):
    args = [str(runner), str(rate), str(channels), str(vector), str(output)]
    if gain:
        args.append(str(gain))
    subprocess.run(args, check=True)
    state = lib.opus_decoder_create(rate, channels, None)
    if not state:
        raise RuntimeError("libopus could not allocate decoder")
    frame_capacity = rate * 120 // 1000
    pcm = (ctypes.c_int16 * (frame_capacity * channels))()
    final_range = ctypes.c_uint32()
    count = declared_mismatch = range_mismatch = differing_frames = differing_samples = total = worst = 0
    first_mismatch = None
    try:
        # OPUS_SET_GAIN takes signed gain in Q8 dB.
        if gain and lib.opus_decoder_ctl(state, 4034, ctypes.c_int(gain)) != 0:
            raise RuntimeError("libopus gain configuration failed")
        with output.open("rb") as candidate:
            for packet, declared in packets(vector):
                count += 1
                frames, actual_range = struct.unpack("<II", candidate.read(8))
                expected = lib.opus_decode(state, packet, len(packet), pcm, frame_capacity, 0)
                if frames != expected or frames > frame_capacity:
                    raise ValueError(f"{vector}: packet {count}: {frames} frames vs {expected}")
                if lib.opus_decoder_ctl(state, 4031, ctypes.byref(final_range)) != 0:
                    raise RuntimeError("libopus final range query failed")
                declared_mismatch += declared != final_range.value
                range_mismatch += actual_range != final_range.value
                size = frames * channels * 2
                total += frames * channels
                actual_pcm = candidate.read(size)
                if len(actual_pcm) != size:
                    raise ValueError(f"{vector}: packet {count}: short PCM record")
                expected_pcm = ctypes.string_at(pcm, size)
                if actual_pcm != expected_pcm:
                    if first_mismatch is None:
                        first_mismatch = count
                    differing_frames += 1
                    for a, b in zip(array.array("h", actual_pcm), array.array("h", expected_pcm)):
                        if a != b:
                            differing_samples += 1
                            worst = max(worst, abs(a-b))
            if candidate.read(1):
                raise ValueError(f"{vector}: extra decoder output")
    finally:
        lib.opus_decoder_destroy(state)
    gain_label = f" gain_q8_db={gain}" if gain else ""
    print(f"{vector.parent.name}/{vector.name} {rate}/{channels}{gain_label}: "
          f"packets={count} range_diff={range_mismatch} reference_range_diff={declared_mismatch} "
          f"pcm_diff={differing_samples}/{total} packets_diff={differing_frames} "
          f"peak={worst} first={first_mismatch}", flush=True)
    return not (declared_mismatch or range_mismatch or differing_samples)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("library", type=Path)
    parser.add_argument("runner", type=Path)
    parser.add_argument("vectors", type=Path, nargs="+")
    parser.add_argument("--rate", action="append", type=int)
    parser.add_argument("--channels", action="append", type=int, choices=[1, 2])
    parser.add_argument("--gain", action="append", type=int, metavar="Q8_DB")
    opt = parser.parse_args()
    if opt.gain and any(not -32768 <= value <= 32767 for value in opt.gain):
        parser.error("gain must fit in a signed 16-bit Q8 dB value")
    lib = load_opus(opt.library)
    print(lib.opus_get_version_string().decode(), flush=True)
    vectors = [vector for path in opt.vectors for vector in
               (sorted(path.glob("testvector*.bit")) if path.is_dir() else [path])]
    if not vectors:
        parser.error("no vectors found")
    passed = True
    with tempfile.TemporaryDirectory() as work:
        output = Path(work) / "decode.records"
        for rate in opt.rate or [8000, 12000, 16000, 24000, 48000]:
            for channels in opt.channels or [1, 2]:
                for gain in opt.gain or [0]:
                    for vector in vectors:
                        passed &= compare(lib, opt.runner, vector, rate, channels, gain, output)
    return 0 if passed else 1

if __name__ == "__main__":
    raise SystemExit(main())
