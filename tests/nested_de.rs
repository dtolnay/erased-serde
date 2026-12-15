use erased_serde::Deserializer;
use std::cell::Cell;
use std::hint::black_box;
use std::thread;

thread_local! {
    static DEEPEST_STACK_ADDRESS: Cell<usize> = const { Cell::new(usize::MAX) };
}

#[inline(never)]
fn stack_address() -> usize {
    let marker = 0u8;
    black_box(&marker) as *const u8 as usize
}

/// Deserialized the way a trait object is: through a function that takes an
/// erased deserializer, which every node erases its own deserializer for.
#[derive(Debug, PartialEq)]
struct Tree(Vec<Tree>);

impl<'de> serde::Deserialize<'de> for Tree {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        DEEPEST_STACK_ADDRESS.with(|deepest| deepest.set(deepest.get().min(stack_address())));
        let children: fn(&mut dyn Deserializer<'de>) -> erased_serde::Result<Vec<Tree>> =
            |deserializer| erased_serde::deserialize(deserializer);
        let mut erased = <dyn Deserializer>::erase(deserializer);
        children(&mut erased)
            .map(Tree)
            .map_err(serde::de::Error::custom)
    }
}

fn stack_used(depth: usize) -> usize {
    let json = "[".repeat(depth) + &"]".repeat(depth);
    DEEPEST_STACK_ADDRESS.with(|deepest| deepest.set(usize::MAX));
    let top = stack_address();
    serde_json::from_str::<Tree>(&json).unwrap();
    top - DEEPEST_STACK_ADDRESS.with(Cell::get)
}

#[test]
fn test_nested() {
    let tree: Tree = serde_json::from_str("[[], [[]]]").unwrap();
    let leaf = || Tree(Vec::new());
    assert_eq!(tree, Tree(vec![leaf(), Tree(vec![leaf()])]));
}

#[test]
#[cfg_attr(miri, ignore = "measures the native stack")]
fn test_nested_stack() {
    // Twice the nesting takes twice the stack. A deserializer erased once more
    // for each level would take four times the stack.
    let (shallow, deep) = thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| (stack_used(50), stack_used(100)))
        .unwrap()
        .join()
        .unwrap();
    assert!(
        deep < 3 * shallow,
        "50 levels take {shallow} bytes of stack, 100 levels take {deep}",
    );
}
