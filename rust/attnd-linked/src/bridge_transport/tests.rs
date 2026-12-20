use super::*;

fn dialing_handle() -> usize {
    let mut w = Writer::new();
    w.u8(DIALING);
    w.u32(1);
    w.u8(0);
    let input = w.as_bytes().to_vec();
    let buf = unsafe { attn_bridge_new(input.as_ptr(), input.len()) };
    let answer = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
    unsafe { border::attn_linked_free(buf) };
    let mut r = Reader(&answer[1..]);
    assert_eq!(r.u8(), MADE);
    r.u64() as usize
}

fn step_with(handle: usize, input: &[u8]) -> (Filled, Vec<u8>) {
    let mut out = vec![0; 1 << 16];
    let filled = unsafe {
        attn_bridge_step(
            handle,
            input.as_ptr(),
            input.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    out.truncate(filled.len);
    (filled, out)
}

fn failure(out: &[u8]) -> Option<String> {
    let mut r = Reader(out);
    while !r.is_empty() {
        match r.u8() {
            FAILED => return Some(r.str()),
            WIRE => {
                r.bytes();
            }
            END => {
                r.u8();
            }
            other => panic!("unexpected record {other}"),
        }
    }
    None
}

fn free(handle: usize) {
    let input = (handle as u64).to_le_bytes();
    unsafe { border::attn_linked_free(attn_bridge_free(input.as_ptr(), input.len())) };
}

#[test]
fn a_second_caller_ends_that_connection_and_no_other() {
    let entered = dialing_handle();
    let other = dialing_handle();
    let (_, hello) = step_with(entered, &[WANT_WIRE]);
    assert_eq!(failure(&hello), None);

    let inside = unsafe { &*(entered as *const Handle) };
    inside.busy.store(true, Ordering::Release);
    let (second, out) = step_with(entered, &[WANT_WIRE]);
    assert!(!second.panicked);
    assert_eq!(failure(&out).as_deref(), Some(SECOND_CALLER));
    inside.busy.store(false, Ordering::Release);

    let (_, out) = step_with(entered, &[WANT_WIRE]);
    assert_eq!(failure(&out).as_deref(), Some(SECOND_CALLER));
    let (_, out) = step_with(other, &[WANT_WIRE]);
    assert_eq!(failure(&out), None);
    free(entered);
    free(other);
}

#[test]
fn a_panic_comes_back_as_an_answer_and_the_process_carries_on() {
    let handle = dialing_handle();
    let (filled, out) = step_with(handle, &[0, 99]);
    assert!(filled.panicked);
    assert_eq!(String::from_utf8(out).unwrap(), "a bridge command 99");
    let (filled, _) = step_with(handle, &[WANT_WIRE]);
    assert!(!filled.panicked);
    free(handle);
}
