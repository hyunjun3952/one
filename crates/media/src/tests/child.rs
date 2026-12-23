use super::*;
use std::io::Read as _;
use std::net::{TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

/// This test program run once more as a program that says it is there, then stays for half a minute.
fn sleeper(at: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "child::tests::a_program_that_stays", "--ignored"])
        .env("ONE_TEST_CHILD", at)
        .stdout(std::process::Stdio::null());
    command
}

#[test]
#[ignore = "run by the tests below as a program of its own"]
fn a_program_that_stays() {
    let Ok(at) = std::env::var("ONE_TEST_CHILD") else {
        return;
    };
    let _there = TcpStream::connect(at).unwrap();
    std::thread::sleep(Duration::from_secs(30));
}

/// Runs the sleeper until `go_on`, asked once it is there, ends the wait. The connection ends with the program.
fn gone_after(go_on: impl Fn() -> bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut there = None;
    let ended = catch_unwind(AssertUnwindSafe(|| {
        run(&mut sleeper(&listener.local_addr().unwrap().to_string()), || {
            there = there.take().or_else(|| listener.accept().ok());
            there.is_none() || go_on()
        })
    }));
    assert!(!matches!(ended, Ok(Ok(Some(_)))), "it ended by itself");
    let (mut there, _) = there.expect("it never started");
    there.set_nonblocking(false).unwrap();
    there.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let began = Instant::now();
    // The end of the stream, or a reset: either way nobody is there any more.
    let left = there.read(&mut [0; 1]);
    assert!(
        !matches!(left, Ok(1..)) && began.elapsed() < Duration::from_secs(5),
        "still running"
    );
}

#[test]
fn a_cancelled_program_is_stopped() {
    gone_after(|| false);
}

/// A panic in what is asked meanwhile, as in the window's progress, must not leave the program behind.
#[test]
fn a_program_is_stopped_when_the_wait_for_it_panics() {
    gone_after(|| panic!("the report broke"));
}

#[test]
fn a_program_that_ends_gives_its_status() {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--list"]).stdout(std::process::Stdio::null());
    assert!(run(&mut command, || true).unwrap().unwrap().success());
}
