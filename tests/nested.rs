use erased_serde::Serialize;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::thread;

thread_local! {
    static LEAF_STACK_ADDRESS: Cell<usize> = const { Cell::new(0) };
}

#[inline(never)]
fn stack_address() -> usize {
    let marker = 0u8;
    black_box(&marker) as *const u8 as usize
}

/// Records how deep the stack is where it is serialized.
struct Leaf;

impl serde::Serialize for Leaf {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        LEAF_STACK_ADDRESS.with(|address| address.set(stack_address()));
        serializer.serialize_unit()
    }
}

/// `leaf` inside `depth` trait objects.
fn nest(leaf: Box<dyn Serialize>, depth: usize) -> Box<dyn Serialize> {
    (0..depth).fold(leaf, |inner, _| Box::new([inner]))
}

fn stack_used(depth: usize) -> usize {
    let value = nest(Box::new(Leaf), depth);
    let top = stack_address();
    serde_json::to_string(&value).unwrap();
    top - LEAF_STACK_ADDRESS.with(Cell::get)
}

#[test]
fn test_nested() {
    let value = nest(Box::new(Leaf), 3);
    assert_eq!(serde_json::to_string(&value).unwrap(), "[[[null]]]");
}

#[test]
fn test_nested_error() {
    // An error of the underlying serializer, not a custom one.
    let value = nest(Box::new(BTreeMap::from([((), 0)])), 3);
    let err = serde_json::to_string(&value).unwrap_err();
    assert_eq!(err.to_string(), "key must be a string");
}

#[test]
#[cfg_attr(miri, ignore = "measures the native stack")]
fn test_nested_stack() {
    // Twice the nesting takes twice the stack. A serializer erased once more
    // for each level would take four times the stack.
    let (shallow, deep) = thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| (stack_used(100), stack_used(200)))
        .unwrap()
        .join()
        .unwrap();
    assert!(
        deep < 3 * shallow,
        "100 levels take {shallow} bytes of stack, 200 levels take {deep}",
    );
}
