use super::*;
use std::time::Instant;

// Other tests ring the process-wide bell too, so this only asserts what a
// stray ring cannot fake: the relayed message arrives, and the wait ends.
#[test]
fn a_relayed_message_ends_the_wait() {
    let (send, from) = mpsc::channel();
    let relayed = relay(from);
    wait(Duration::ZERO); // clear any earlier ring

    let started = Instant::now();
    send.send(7).unwrap();
    wait(Duration::from_secs(5));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the ring woke it"
    );
    assert_eq!(relayed.recv_timeout(Duration::from_secs(1)), Ok(7));

    drop(send);
    assert_eq!(
        relayed.recv_timeout(Duration::from_secs(1)),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "a hung-up sender hangs up the relay"
    );
}
