//! Exercise shutdown while an application record is still queued.
use super::*;

#[derive(Clone, Copy, Debug)]
enum End {
    Eof,
    DataEof,
    Notify,
    Together,
    Separate,
}

fn open<'a>(
    client: &'a impl Client,
    cfg: &'a Arc<ServerConfig>,
    c: &'a Control,
    end: End,
) -> impl Read + Write + 'a {
    let data = matches!(end, End::DataEof | End::Together | End::Separate);
    let notify = matches!(end, End::Notify | End::Together | End::Separate);
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            s.read_exact(&mut [0]).unwrap();
            checks::reply(&mut s, b"r");
            s.read_exact(&mut [0]).unwrap();
            if data {
                checks::reply(&mut s, b"ok");
            }
            if notify {
                s.conn.send_close_notify();
                s.flush().unwrap();
            }
        },
        |addr| {
            let mut s = client.open("localhost", Transport(dial(addr), c)).unwrap();
            checks::reply(&mut s, b"p");
            let mut ready = [0];
            s.read_exact(&mut ready).unwrap();
            assert_eq!(ready, *b"r");
            checks::reply(&mut s, b"q");
            let records = usize::from(data) + usize::from(notify);
            c.input.set(if records == 0 {
                Input::Eof
            } else {
                Input::Closing(records, matches!(end, End::Separate))
            });
            c.calls.set(Calls::default());
            s
        },
    )
    .1
}
fn exercise(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    end: End,
    start: Output,
    op: Op,
    stop: Output,
) -> Vec<Observation> {
    let c = Control::new();
    let mut s = open(client, cfg, &c, end);
    let mut run = |op| {
        let mut data = [0];
        let result = invoke(&mut s, op, &mut data).map_err(|e| (e.kind(), e.to_string()));
        Observation {
            result,
            data,
            calls: c.calls.take(),
        }
    };
    c.output.set(start);
    let mut obs = vec![run(Op::Write)];
    assert_eq!(obs[0].result, Ok(4));
    c.output.set(stop);
    for step in [op, Op::Read, Op::Read, Op::EmptyRead, Op::Write, Op::Flush] {
        obs.push(run(step));
    }
    c.output.set(Output::Pass);
    for step in [
        Op::Flush,
        Op::Read,
        Op::Read,
        Op::Read,
        Op::EmptyRead,
        Op::Write,
        Op::Flush,
    ] {
        obs.push(run(step));
    }
    obs
}
pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for end in [
        End::Eof,
        End::DataEof,
        End::Notify,
        End::Together,
        End::Separate,
    ] {
        for start in [Output::Block, Output::Zero] {
            for op in [
                Op::Read,
                Op::EmptyRead,
                Op::Write,
                Op::EmptyWrite,
                Op::Flush,
            ] {
                for stop in [
                    Output::Block,
                    Output::Zero,
                    Output::Broken,
                    Output::Short,
                    Output::Pass,
                ] {
                    let a = exercise(&old, cfg, end, start, op, stop);
                    let b = exercise(&new, cfg, end, start, op, stop);
                    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                        assert_eq!(x, y, "{end:?} {start:?} {op:?} {stop:?} step {i}");
                    }
                    count += a.len();
                }
            }
        }
    }
    eprintln!("{count} shutdown comparisons passed");
}
