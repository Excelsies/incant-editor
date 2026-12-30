//! Reads requests from standard input and answers on standard output; see docs/protocol.md.

mod blocks;
mod memory;
mod session;
mod wire;

use session::Session;
use std::io::{self, BufReader, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError, sync_channel};
use std::time::Duration;

/// How long nothing is asked before memory goes back: not between two keys, and once for many documents that close.
const PAUSE: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    // The usual message may hold text of a document, and a host that does not read this output would stop the engine
    // once it is full. A failure is told in the reply; this says where it was, for the first ones.
    static TOLD: AtomicUsize = AtomicUsize::new(0);
    std::panic::set_hook(Box::new(|failure| {
        if let Some(place) = failure.location()
            && TOLD.fetch_add(1, Relaxed) < 20
        {
            // Nobody may be there to read it.
            let _ = writeln!(io::stderr(), "incant-engine: failed at {}:{}", place.file(), place.line());
        }
    }));
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        // The host closed its end; there is nobody to tell.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("incant-engine: {e}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> io::Result<()> {
    // One request waits; the rest stay with a host that sends faster than it reads the answers.
    let (send, receive) = sync_channel(1);
    // Input has its own thread so that reading ahead stops as soon as a request comes.
    std::thread::spawn(move || {
        let mut input = BufReader::with_capacity(1 << 16, io::stdin());
        loop {
            let frame = wire::read_frame(&mut input);
            let last = !matches!(frame, Ok(Some(_)));
            if send.send(frame).is_err() || last {
                return;
            }
        }
    });
    let mut output = io::stdout().lock();
    let mut session = Session::new();
    let mut busy = false;
    let mut gave_back = false;
    loop {
        let frame = if busy {
            match receive.try_recv() {
                Ok(frame) => Some(frame),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        } else {
            let next = if gave_back {
                receive.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                receive.recv_timeout(PAUSE)
            };
            match next {
                Ok(frame) => Some(frame),
                Err(RecvTimeoutError::Timeout) => {
                    memory::give_back();
                    gave_back = true;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        gave_back = false;
        match frame {
            Some(frame) => {
                let Some(frame) = frame? else {
                    // What was asked before the end still gets its answer.
                    while busy {
                        busy = read_on(&mut session, &mut output)?;
                    }
                    return Ok(());
                };
                let replies = session.answer(&frame).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                for reply in replies {
                    reply.send(&mut output)?;
                }
                while let Some(part) = session.next_part() {
                    part.send(&mut output)?;
                }
                busy = true;
            }
            None => busy = read_on(&mut session, &mut output)?,
        }
    }
}

/// Reads one slice, and says whether there is more to read.
fn read_on(session: &mut Session, output: &mut impl Write) -> io::Result<bool> {
    let (replies, more) = session.read_on();
    for reply in replies {
        reply.send(output)?;
    }
    Ok(more)
}
