use cel::fast::{EvalContext, FieldType, Filter, Schema};

fn main() {
    let mut s = Schema::new();
    let port = s.add_field("port", FieldType::Int);
    let method = s.add_field("method", FieldType::String);
    let path = s.add_field("path", FieldType::String);

    // Just check if each expression compiles and its timing
    let exprs = &[
        ("int ==", "port == 80"),
        ("int !=", "port != 80"),
        ("int <", "port < 1024"),
        ("int >", "port > 1024"),
        ("int >=", "port >= 1024"),
        ("int <=", "port <= 1024"),
        ("str ==", "method == 'GET'"),
        ("str !=", "method != 'GET'"),
        ("str <", "method < 'POST'"),
        ("str >", "method > 'POST'"),
        ("str >=", "method >= 'POST'"),
        ("str <=", "method <= 'POST'"),
        ("startsWith", "method.startsWith('G')"),
        ("endsWith", "method.endsWith('T')"),
        ("contains", "method.contains('ET')"),
        ("matches", "method.matches('G.*')"),
        ("arith+", "port + 100 >= 1024"),
        ("arith-", "port - 100 == 0"),
        ("in int", "port in [80, 443, 8080]"),
        ("in str", "method in ['GET', 'POST']"),
        ("AND", "port == 80 && method == 'GET'"),
        ("OR", "port == 80 || port == 443"),
        ("NOT", "!(port == 80)"),
        ("ternary", "port == 80 ? method == 'GET' : method == 'POST'"),
        ("size()", "path.size() == 5"),
    ];

    for (name, expr) in exprs {
        match Filter::compile(expr, &s) {
            Ok(f) => {
                let mut ctx = EvalContext::new(&s);
                ctx.set_i64(port, 80);
                ctx.set_str(method, "GET");
                ctx.set_str(path, "/api");
                match f.eval(&ctx) {
                    Ok(_) => println!("  OK  {} = {}", name, expr),
                    Err(e) => println!("  EVAL FAIL {} = {} => {}", name, expr, e),
                }
            }
            Err(e) => println!("  COMPILE FAIL {} = {} => {}", name, expr, e),
        }
    }
}
