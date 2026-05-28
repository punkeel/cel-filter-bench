//! Benchmark: FnTable + literal inlining vs runtime dispatch.
//! Run: cargo run --release --example fn_table_bench
use cel::objects::Value;
use cel::vm::compiler::{compile_expression, compile_expression_with_fns, FnTable, RawFunction};
use cel::Context;
use std::sync::Arc;
use std::time::Instant;

fn median_ns<F: FnMut()>(mut f: F) -> f64 {
    let warmup = Instant::now();
    while warmup.elapsed().as_millis() < 100 { f(); }
    let mut times = Vec::new();
    let start = Instant::now();
    while start.elapsed().as_millis() < 500 {
        let batch = Instant::now();
        for _ in 0..10000 { f(); }
        times.push(batch.elapsed().as_nanos() as f64 / 10000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = times.len() / 2;
    if times.len() % 2 == 0 { (times[mid-1] + times[mid]) / 2.0 } else { times[mid] }
}

fn main() {
    println!("═══════════════════════════════════════════════════════");
    println!("  FnTable + Literal Inlining — Speedup Comparison");
    println!("═══════════════════════════════════════════════════════\n");

    // ── Setup: context with all user functions ───────────────────
    let mut ctx = Context::empty();
    ctx.add_function("answer", || -> i64 { 42 });
    ctx.add_function("double", |n: i64| -> i64 { n * 2 });
    ctx.add_function("max", |a: i64, b: i64, c: i64| -> i64 { a.max(b).max(c) });
    ctx.add_function("min", |a: i64, b: i64| -> i64 { a.min(b) });

    // ── answer() == 42 ──────────────────────────────────────────
    let expr = cel::Program::compile("answer() == 42").unwrap();
    let p_no_table = compile_expression(&expr.expression(), &[]);
    let mut ft = FnTable::new();
    ft.insert("answer", Arc::new(|_: &[Value]| Ok(Value::Int(42))));
    let p_with_table = compile_expression_with_fns(&expr.expression(), &[], Some(&ft));
    let b = median_ns(|| { std::hint::black_box(p_no_table(&ctx).unwrap()); });
    let o = median_ns(|| { std::hint::black_box(p_with_table(&ctx).unwrap()); });
    println!("{:25}  {:>8.1} ns  {:>8.1} ns  {:>5.1}×", "answer() == 42", b, o, b / o);

    // ── double(21) == 42 ────────────────────────────────────────
    let expr = cel::Program::compile("double(21) == 42").unwrap();
    let p_no_table = compile_expression(&expr.expression(), &[]);
    let mut ft = FnTable::new();
    ft.insert("double", Arc::new(|args: &[Value]| {
        if let Some(Value::Int(n)) = args.first() { Ok(Value::Int(n * 2)) } else { Ok(Value::Null) }
    }));
    let p_with_table = compile_expression_with_fns(&expr.expression(), &[], Some(&ft));
    let b = median_ns(|| { std::hint::black_box(p_no_table(&ctx).unwrap()); });
    let o = median_ns(|| { std::hint::black_box(p_with_table(&ctx).unwrap()); });
    println!("{:25}  {:>8.1} ns  {:>8.1} ns  {:>5.1}×", "double(21) == 42", b, o, b / o);

    // ── max(1, 2, 3) == 3 ───────────────────────────────────────
    let expr = cel::Program::compile("max(1, 2, 3) == 3").unwrap();
    let p_no_table = compile_expression(&expr.expression(), &[]);
    let mut ft = FnTable::new();
    ft.insert("max", Arc::new(|args: &[Value]| {
        args.iter().filter_map(|v| if let Value::Int(n) = v { Some(*n) } else { None }).max()
            .map_or(Ok(Value::Null), |n| Ok(Value::Int(n)))
    }));
    let p_with_table = compile_expression_with_fns(&expr.expression(), &[], Some(&ft));
    let b = median_ns(|| { std::hint::black_box(p_no_table(&ctx).unwrap()); });
    let o = median_ns(|| { std::hint::black_box(p_with_table(&ctx).unwrap()); });
    println!("{:25}  {:>8.1} ns  {:>8.1} ns  {:>5.1}×", "max(1, 2, 3) == 3", b, o, b / o);

    // ── min(-1, 0) == -1 ────────────────────────────────────────
    let expr = cel::Program::compile("min(-1, 0) == -1").unwrap();
    let p_no_table = compile_expression(&expr.expression(), &[]);
    let mut ft = FnTable::new();
    ft.insert("min", Arc::new(|args: &[Value]| {
        args.iter().filter_map(|v| if let Value::Int(n) = v { Some(*n) } else { None }).min()
            .map_or(Ok(Value::Null), |n| Ok(Value::Int(n)))
    }));
    let p_with_table = compile_expression_with_fns(&expr.expression(), &[], Some(&ft));
    let b = median_ns(|| { std::hint::black_box(p_no_table(&ctx).unwrap()); });
    let o = median_ns(|| { std::hint::black_box(p_with_table(&ctx).unwrap()); });
    println!("{:25}  {:>8.1} ns  {:>8.1} ns  {:>5.1}×", "min(-1, 0) == -1", b, o, b / o);

    // ── 42 == 42 (double literal) ───────────────────────────────
    let expr = cel::Program::compile("42 == 42").unwrap();
    let p = compile_expression(&expr.expression(), &[]);
    let b = median_ns(|| { std::hint::black_box(p(&ctx).unwrap()); });
    let o = median_ns(|| { std::hint::black_box(p(&ctx).unwrap()); });
    println!("{:25}  {:>8.1} ns  {:>8.1} ns  {:>5.1}×", "42 == 42 (both lit)", b, o, b / o);

    println!();
}
