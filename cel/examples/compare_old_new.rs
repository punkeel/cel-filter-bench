//! Old API (AST) vs FilterNode vs New CompiledExpr — all ± matches.
//! Run: cargo run --release --example compare_old_new

use cel::context::Context;
use cel::fast::{EvalContext, FieldType, Filter, Schema};
use cel::Program;
use std::time::Instant;

fn median_ns<F: FnMut()>(label: &str, mut f: F) -> f64 {
    let warmup = Instant::now();
    while warmup.elapsed().as_millis() < 50 { f(); }
    let mut times = Vec::new();
    let start = Instant::now();
    while start.elapsed().as_millis() < 500 {
        let batch = Instant::now();
        for _ in 0..1000 { f(); }
        times.push(batch.elapsed().as_nanos() as f64 / 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = times.len() / 2;
    if times.len() % 2 == 0 { (times[mid-1] + times[mid]) / 2.0 } else { times[mid] }
}

struct Pattern {
    label: &'static str,
    expr: &'static str,
    fields: &'static [(&'static str, FieldType)],
    /// (pos_ints, pos_strs, neg_ints, neg_strs)
    pos_ints: &'static [i64],
    pos_strs: &'static [&'static str],
    neg_ints: &'static [i64],
    neg_strs: &'static [&'static str],
}

fn main() {
    println!("══════════════════════════════════════════════════════════════════");
    println!("  OLD AST  vs  FILTER NODE  vs  NEW (CompiledExpr)");
    println!("  Every expression: positive match (+) and negative match (-)");
    println!("══════════════════════════════════════════════════════════════════\n");

    let patterns = vec![
        Pattern {
            label: "port == 80",
            expr: "port == 80",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[80], pos_strs: &[""],
            neg_ints: &[8080], neg_strs: &[""],
        },
        Pattern {
            label: "port != 80",
            expr: "port != 80",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[80], pos_strs: &[""],
            neg_ints: &[8080], neg_strs: &[""],
        },
        Pattern {
            label: "port >= 1024",
            expr: "port >= 1024",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[2048], pos_strs: &[""],
            neg_ints: &[512], neg_strs: &[""],
        },
        Pattern {
            label: "port < 1024",
            expr: "port < 1024",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[512], pos_strs: &[""],
            neg_ints: &[2048], neg_strs: &[""],
        },
        Pattern {
            label: "port <= 8080",
            expr: "port <= 8080",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[80], pos_strs: &[""],
            neg_ints: &[9090], neg_strs: &[""],
        },
        Pattern {
            label: "port > 8080",
            expr: "port > 8080",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[9090], pos_strs: &[""],
            neg_ints: &[80], neg_strs: &[""],
        },
        Pattern {
            label: "method == 'GET'",
            expr: "method == 'GET'",
            fields: &[("method", FieldType::String)],
            pos_ints: &[0], pos_strs: &["GET"],
            neg_ints: &[0], neg_strs: &["POST"],
        },
        Pattern {
            label: "method != 'GET'",
            expr: "method != 'GET'",
            fields: &[("method", FieldType::String)],
            pos_ints: &[0], pos_strs: &["GET"],
            neg_ints: &[0], neg_strs: &["POST"],
        },
        Pattern {
            label: "port >= 80 && <= 8080",
            expr: "port >= 80 && port <= 8080",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[443], pos_strs: &[""],
            neg_ints: &[1], neg_strs: &[""],
        },
        Pattern {
            label: "port==443 OR method==GET",
            expr: "port == 443 || method == 'GET'",
            fields: &[("port", FieldType::Int), ("method", FieldType::String)],
            pos_ints: &[443, 0], pos_strs: &["", "GET"],
            neg_ints: &[80, 0], neg_strs: &["", "POST"],
        },
        Pattern {
            label: "complex OR/AND",
            expr: "port == 443 || (method == 'POST' && path.startsWith('/api'))",
            fields: &[("port", FieldType::Int), ("method", FieldType::String), ("path", FieldType::String)],
            pos_ints: &[443, 0, 0], pos_strs: &["", "POST", "/api/v2/users"],
            neg_ints: &[80, 0, 0], neg_strs: &["", "POST", "/other"],
        },
        Pattern {
            label: "path.startsWith /api",
            expr: "path.startsWith('/api')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/api/v2/users"],
            neg_ints: &[0], neg_strs: &["/public"],
        },
        Pattern {
            label: "path.endsWith .html",
            expr: "path.endsWith('.html')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/index.html"],
            neg_ints: &[0], neg_strs: &["/index.php"],
        },
        Pattern {
            label: "path.contains api",
            expr: "path.contains('api')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/api/v2/users"],
            neg_ints: &[0], neg_strs: &["/other"],
        },
        Pattern {
            label: "path.matches regex",
            expr: "path.matches('^/api/.*$')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/api/v2/users"],
            neg_ints: &[0], neg_strs: &["/not-api/users"],
        },
        Pattern {
            label: "port + 1 == 81",
            expr: "port + 1 == 81",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[80], pos_strs: &[""],
            neg_ints: &[99], neg_strs: &[""],
        },
        Pattern {
            label: "port * 2 > 200",
            expr: "port * 2 > 200",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[150], pos_strs: &[""],
            neg_ints: &[50], neg_strs: &[""],
        },
        Pattern {
            label: "port in [80,443,…]",
            expr: "port in [80, 443, 8080, 8443, 9090]",
            fields: &[("port", FieldType::Int)],
            pos_ints: &[443], pos_strs: &[""],
            neg_ints: &[9999], neg_strs: &[""],
        },
        Pattern {
            label: "contains(fn style)",
            expr: "contains(path, '/api')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/api/v2/users"],
            neg_ints: &[0], neg_strs: &["/other"],
        },
        Pattern {
            label: "!startsWith('/admin')",
            expr: "!path.startsWith('/admin')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/api/v2/users"],
            neg_ints: &[0], neg_strs: &["/admin/users"],
        },
        Pattern {
            label: "multi-contains (OR 3)",
            expr: "path.contains('api') || path.contains('v2') || path.contains('rest')",
            fields: &[("path", FieldType::String)],
            pos_ints: &[0], pos_strs: &["/api/v2/rest"],
            neg_ints: &[0], neg_strs: &["/other/v1/plain"],
        },
    ];

    for p in &patterns {
        println!("── {} ──", p.label);
        println!("   expr: {}", p.expr);

        // Build schema
        let mut schema = Schema::new();
        let mut handles = Vec::new();
        for (name, ft) in p.fields {
            handles.push(schema.add_field(name, *ft));
        }

        // ── 1. OLD AST: Program::execute ──
        let prog = Program::compile(p.expr).unwrap();
        let mut ctx = Context::default();
        for (i, (name, _)) in p.fields.iter().enumerate() {
            if *name == "port" {
                ctx.add_variable(*name, p.pos_ints[i]).unwrap();
            } else {
                ctx.add_variable(*name, p.pos_strs[i].to_string()).unwrap();
            }
        }
        let old_pos = median_ns("old+", || { std::hint::black_box(prog.execute(&ctx).unwrap()); });
        let mut ctxn = Context::default();
        for (i, (name, _)) in p.fields.iter().enumerate() {
            if *name == "port" {
                ctxn.add_variable(*name, p.neg_ints[i]).unwrap();
            } else {
                ctxn.add_variable(*name, p.neg_strs[i].to_string()).unwrap();
            }
        }
        let old_neg = median_ns("old-", || { std::hint::black_box(prog.execute(&ctxn).unwrap()); });

        // ── 2. FILTER NODE: bind_vars + FilterNode::eval ──
        let tree = prog.compile_tree();
        let tree_pos = if let Some(t) = tree {
            let vars = t.bind_vars(&ctx);
            median_ns("tr+", || { std::hint::black_box(t.filter.eval(&vars)); })
        } else { 0.0 };
        let tree_neg = if let Some(ref t) = tree {
            let vars = t.bind_vars(&ctxn);
            median_ns("tr-", || { std::hint::black_box(t.filter.eval(&vars)); })
        } else { 0.0 };

        // ── 3. NEW CompiledExpr: Filter::eval_bool ──
        let filter = Filter::compile(p.expr, &schema).ok();
        let new_pos = if let Some(ref f) = filter {
            let mut ectx = EvalContext::new(&schema);
            for (i, (_, ft)) in p.fields.iter().enumerate() {
                match ft {
                    FieldType::Int => ectx.set_i64(handles[i], p.pos_ints[i]),
                    FieldType::String => ectx.set_str(handles[i], p.pos_strs[i]),
                    _ => {}
                }
            }
            median_ns("new+", || { std::hint::black_box(f.eval_bool(&ectx)); })
        } else { 0.0 };
        let new_neg = if let Some(ref f) = filter {
            let mut ectx = EvalContext::new(&schema);
            for (i, (_, ft)) in p.fields.iter().enumerate() {
                match ft {
                    FieldType::Int => ectx.set_i64(handles[i], p.neg_ints[i]),
                    FieldType::String => ectx.set_str(handles[i], p.neg_strs[i]),
                    _ => {}
                }
            }
            median_ns("new-", || { std::hint::black_box(f.eval_bool(&ectx)); })
        } else { 0.0 };

        println!("         │  Old AST  │ FilterNode│ New(Comp)");
        println!("  ───────┼───────────┼───────────┼──────────");
        println!("  match +│ {:>8.1} ns│ {:>8.1} ns│ {:>8.1} ns",
            old_pos, tree_pos, new_pos);
        println!("  match -│ {:>8.1} ns│ {:>8.1} ns│ {:>8.1} ns",
            old_neg, tree_neg, new_neg);
        let old_vs_new = if new_pos > 0.0 { old_pos / new_pos } else { 0.0 };
        println!("  old/new│ {:>8.1}×   │          │", old_vs_new);
        println!();
    }

    println!("══════════════════════════════════════════════════════════════════");
}
