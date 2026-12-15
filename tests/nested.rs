use erased_serde::serialize_trait_object;
use serde::ser::{Error as _, Serialize, SerializeMap, SerializeStruct, Serializer};
use std::cell::Cell;
use std::hint::black_box;
use std::panic::{self, AssertUnwindSafe};
use std::thread;

trait Node: erased_serde::Serialize {}

serialize_trait_object!(Node);

/// A trait object that holds another one, in each position a serializer hands a value on from.
enum Branch {
    Seq(Box<dyn Node>),
    Map(Box<dyn Node>),
    Struct(Box<dyn Node>),
    Newtype(Box<dyn Node>),
    Some(Box<dyn Node>),
    /// A key no JSON map takes.
    BadKey(Box<dyn Node>),
}

impl Node for Branch {}

impl Serialize for Branch {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Branch::Seq(child) => serializer.collect_seq([child]),
            Branch::Map(child) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("k", child)?;
                map.end()
            }
            Branch::Struct(child) => {
                let mut fields = serializer.serialize_struct("Branch", 1)?;
                fields.serialize_field("f", child)?;
                fields.end()
            }
            Branch::Newtype(child) => serializer.serialize_newtype_struct("Branch", child),
            Branch::Some(child) => serializer.serialize_some(child),
            Branch::BadKey(child) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry(&[0u8], child)?;
                map.end()
            }
        }
    }
}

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

impl Node for Leaf {}

impl Serialize for Leaf {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        LEAF_STACK_ADDRESS.with(|address| address.set(stack_address()));
        serializer.serialize_str("leaf")
    }
}

struct Kaboom;

impl Node for Kaboom {}

impl Serialize for Kaboom {
    fn serialize<S>(&self, _: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        Err(S::Error::custom("kaboom"))
    }
}

struct Panics;

impl Node for Panics {}

impl Serialize for Panics {
    fn serialize<S>(&self, _: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        panic!("panic in serialize");
    }
}

const SHAPES: [fn(Box<dyn Node>) -> Branch; 5] = [
    Branch::Seq,
    Branch::Map,
    Branch::Struct,
    Branch::Newtype,
    Branch::Some,
];

/// `leaf` inside `depth` trait objects, the outermost a sequence.
fn nest(leaf: Box<dyn Node>, depth: usize) -> Box<dyn Node> {
    (0..depth).rev().fold(leaf, |child, level| {
        Box::new(SHAPES[level % SHAPES.len()](child))
    })
}

/// The stack between a call to serialize `depth` nested trait objects and the leaf inside them.
fn stack_used(depth: usize) -> usize {
    let value = nest(Box::new(Leaf), depth);
    let top = stack_address();
    serde_json::to_string(&value).unwrap();
    top - LEAF_STACK_ADDRESS.with(Cell::get)
}

#[test]
fn test_nested_output() {
    let value = nest(Box::new(Leaf), 7);
    assert_eq!(
        serde_json::to_string(&value).unwrap(),
        r#"[{"k":{"f":[{"k":"leaf"}]}}]"#,
    );
}

#[test]
#[cfg_attr(miri, ignore = "measures the native stack")]
fn test_nested_stack_is_linear() {
    // Each trait object is serialized through a serializer erased once, however many trait
    // objects it is inside, so twice the nesting takes twice the stack. A serializer erased once
    // more for each level would take four times the stack.
    let (shallow, deep) = thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| (stack_used(100), stack_used(200)))
        .unwrap()
        .join()
        .unwrap();
    assert!(
        deep < 3 * shallow,
        "100 levels take {shallow} bytes of stack, 200 levels take {deep}",
    );
}

#[test]
fn test_nested_error_custom() {
    let value = nest(Box::new(Kaboom), 7);
    let err = serde_json::to_string(&value).unwrap_err();
    assert_eq!(err.to_string(), "kaboom");
}

#[test]
fn test_nested_error_of_the_serializer() {
    let value = nest(Box::new(Branch::BadKey(Box::new(Leaf))), 7);
    let err = serde_json::to_string(&value).unwrap_err();
    assert_eq!(err.to_string(), "key must be a string");
}

#[test]
fn test_nested_panic() {
    let value = nest(Box::new(Panics), 7);
    let result = panic::catch_unwind(AssertUnwindSafe(|| serde_json::to_string(&value)));
    assert!(result.is_err());
}
