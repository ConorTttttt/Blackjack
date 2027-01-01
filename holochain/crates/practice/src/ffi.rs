//! How the UI calls in, as JSON: it puts the call at [`alloc`]'s address, and
//! [`call`] answers with the length and then the text of `{"Ok": …}` or `{"Err": …}`.

use std::cell::RefCell;

use crate::{Call, Practice};

thread_local! {
    static PRACTICE: RefCell<Practice> = RefCell::default();
    static INPUT: RefCell<Vec<u8>> = RefCell::default();
    static OUTPUT: RefCell<Vec<u8>> = RefCell::default();
}

/// Room for a call of `len` bytes.
#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|input| {
        *input = vec![0; len];
        input.as_mut_ptr()
    })
}

/// Make the call that was put in place. The answer stays there until the next one.
#[no_mangle]
pub extern "C" fn call() -> *const u8 {
    let answer = INPUT
        .with_borrow(|input| serde_json::from_slice::<Call>(input))
        .map_err(|e| e.to_string())
        .and_then(|call| PRACTICE.with_borrow_mut(|practice| practice.call(call)));
    let text = serde_json::to_vec(&answer).unwrap_or_default();
    OUTPUT.with_borrow_mut(|output| {
        *output = (text.len() as u32).to_le_bytes().to_vec();
        output.extend(text);
        output.as_ptr()
    })
}
