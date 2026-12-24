/// C2 from re-review #10: a job that panics still answers.
#[test]
fn a_panicking_job_still_answers() {
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        let r: Result<u32, String> = super::settle(|| panic!("reader crashed"), || Err("crashed".into()));
        let _ = tx.send(r);
    });
    t.join().unwrap();
    assert_eq!(rx.recv().unwrap(), Err("crashed".to_string()));
    assert_eq!(super::settle(|| 5, || 0), 5);
}
