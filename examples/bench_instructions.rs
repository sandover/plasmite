//! Count instructions in deterministic codec work, excluding fixture setup.
use plasmite::view::MessageView;
use std::hint::black_box;

#[unsafe(no_mangle)]
#[inline(never)]
fn plasmite_counted_operation(operation: &mut dyn FnMut(), iterations: usize) {
    for _ in 0..iterations {
        black_box(&mut *operation)();
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let [_, operation, fixture, iterations] = args.as_slice() else {
        panic!("usage: bench_instructions encode|decode FIXTURE ITERATIONS");
    };
    let iterations = iterations.parse().expect("positive iteration count");
    assert!(iterations > 0);
    let json = std::fs::read(fixture).expect("read fixture");
    let document = MessageView::from_json(&json, &[]).expect("prepare fixture");
    let expected: serde_json::Value = serde_json::from_slice(&json).unwrap();
    let decoded: serde_json::Value =
        serde_json::from_slice(&document.data().to_json().unwrap()).unwrap();
    assert_eq!(decoded, expected);
    match operation.as_str() {
        "encode" => plasmite_counted_operation(
            &mut || {
                black_box(MessageView::from_json(black_box(&json), &[]).unwrap());
            },
            iterations,
        ),
        "decode" => plasmite_counted_operation(
            &mut || {
                black_box(black_box(document.data()).to_json().unwrap());
            },
            iterations,
        ),
        _ => panic!("unknown operation {operation}"),
    }
}
