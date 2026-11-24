//! Count instructions in deterministic codec work, excluding fixture setup.
use plasmite::api::lite3::Lite3Buf;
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
    let json = std::fs::read_to_string(fixture).expect("read fixture");
    let document = Lite3Buf::from_json_str(&json).expect("encode fixture");
    let expected: serde_json::Value = serde_json::from_str(&json).unwrap();
    let decoded: serde_json::Value =
        serde_json::from_str(&document.as_doc().to_json(false).unwrap()).unwrap();
    assert_eq!(decoded, expected);
    match operation.as_str() {
        "encode" => plasmite_counted_operation(
            &mut || {
                black_box(Lite3Buf::from_json_str(black_box(&json)).unwrap());
            },
            iterations,
        ),
        "decode" => plasmite_counted_operation(
            &mut || {
                black_box(black_box(document.as_doc()).to_json(false).unwrap());
            },
            iterations,
        ),
        _ => panic!("unknown operation {operation}"),
    }
}
