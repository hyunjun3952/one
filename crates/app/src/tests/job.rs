use super::*;

#[test]
fn a_panic_becomes_its_message() {
    assert_eq!(caught(|| 7), Ok(7));
    let fixed = caught(|| -> u8 { panic!("a fixed text") }).unwrap_err();
    assert!(fixed.contains("a fixed text"), "{fixed}");
    let n = 3;
    let formatted = caught(|| -> u8 { panic!("{n} broken") }).unwrap_err();
    assert!(formatted.contains("3 broken"), "{formatted}");
    assert!(caught(|| -> u8 { std::panic::panic_any(5_u8) }).is_err());
}

/// A window waits for the result; a thread that died must still give it one, or the window never closes.
#[test]
fn a_worker_that_panics_still_gives_a_result() {
    let job: Job<Result<u32, String>> = Job::default();
    job.worker().run(|| Ok(4));
    assert_eq!(job.take(), Some(Ok(4)));
    job.worker().run(|| panic!("the reader broke"));
    let Some(Err(text)) = job.take() else {
        panic!("a panic left no result");
    };
    assert!(text.contains("the reader broke"), "{text}");
    assert_eq!(job.take(), None);
}

/// The window is closed, another project is opened or the app ends: the job goes, and its thread must hear of it.
#[test]
fn a_job_given_up_tells_its_thread_to_stop() {
    let job: Job<u8> = Job::default();
    let worker = job.worker();
    assert!(!worker.cancelled());
    drop(job);
    assert!(worker.cancelled());
    // Told to stop, but still there to say what became of it.
    let job = Job::default();
    let worker = job.worker();
    job.cancel();
    assert!(worker.cancelled() && job.cancelled());
    worker.finish(1);
    assert_eq!(job.take(), Some(1));
}
