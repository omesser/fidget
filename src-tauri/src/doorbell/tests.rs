use super::*;
use std::time::Instant;

// Other tests ring the process-wide bell too, so a wake before the message
// arrives is a stray ring and the test waits again. The relay rings after it
// sends, so a quick wake with the message in hand is the relay's own ring.
#[test]
fn a_relayed_message_ends_the_wait() {
    let (send, from) = mpsc::channel();
    let relayed = relay(from);
    wait(Duration::ZERO); // clear any earlier ring

    let started = Instant::now();
    let sender = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        send.send(7).unwrap();
        send
    });
    let mut delivered = relayed.try_recv();
    while delivered.is_err() && started.elapsed() < Duration::from_secs(1) {
        wait(Duration::from_secs(1));
        delivered = relayed.try_recv();
    }
    assert_eq!(delivered, Ok(7));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "the ring woke it"
    );

    drop(sender.join().unwrap());
    assert_eq!(
        relayed.recv_timeout(Duration::from_secs(1)),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "a hung-up sender hangs up the relay"
    );
}
