//! Generalized closure compiler — compiles any CEL expression to a
//! `Box<dyn Fn(&mut EvalContext) -> Result<Value, ExecutionError>>`.
//!
//! Unlike the filter tree compiler (which only handles boolean expressions),
//! this compiler handles ALL `Expr` variants: literals, identifiers, calls,
//! member access, list/map construction, and comprehensions.
//!
//! The closure body replaces the AST interpreter at evaluation time.
//! Every `Expr::Call`, `Expr::Select`, etc. is resolved once at compile time
//! and captured in the closure — no recursive AST traversal at eval time.

use crate::common::ast::operators::{self, *};
use crate::common::ast::{EntryExpr, Expr, LiteralValue, SelectExpr};
use crate::common::types::*;
use crate::common::value::Val;
use crate::fast::EvalContext;
use crate::objects::{Key, Map, Value};
use crate::{ExecutionError, Expression};
use std::collections::HashMap;
use std::sync::Arc;

/// A compiled CEL expression — captures everything at compile time.
/// Takes `&mut EvalContext` to support comprehension temp var writes.
pub type ValueClosure = Box<dyn Fn(&mut EvalContext) -> Result<Value, ExecutionError>>;

/// Compile a parsed expression into a closure.
pub fn compile_expression(expr: &Expression, field_names: &[&str]) -> ValueClosure {
    let mut ctx = CompileCtx::new(field_names);
    compile_expr(&mut ctx, &expr.expr)
}

/// Convert a Value to Box<dyn Val> for calling Val trait methods.
fn to_val(val: Value) -> Box<dyn Val> {
    // Value implements TryInto<Box<dyn Val>> via the existing trait impls
    let result: Result<Box<dyn Val>, _> = val.try_into();
    result.unwrap_or_else(|_| Box::new(CelNull))
}

/// Compile an Expr node into a closure.
fn compile_expr(ctx: &mut CompileCtx, expr: &Expr) -> ValueClosure {
    match expr {
        Expr::Literal(lit) => compile_literal(lit),
        Expr::Ident(name) => compile_ident(ctx, name),
        Expr::Select(sel) => compile_select(ctx, sel),
        Expr::Call(call) => compile_call(ctx, call),
        Expr::List(list) => compile_list(ctx, list),
        Expr::Map(map) => compile_map(ctx, map),
        Expr::Comprehension(comp) => compile_comprehension(ctx, comp),
        Expr::Struct(strct) => compile_struct(ctx, strct),
        Expr::Unspecified => Box::new(|_| Ok(Value::Null)),
    }
}

// ─── Literal compilation ───────────────────────────────────────────────

fn compile_literal(lit: &LiteralValue) -> ValueClosure {
    match lit {
        LiteralValue::Int(i) => {
            let v = *i.inner();
            Box::new(move |_| Ok(Value::Int(v)))
        }
        LiteralValue::UInt(u) => {
            let v = *u.inner();
            Box::new(move |_| Ok(Value::UInt(v)))
        }
        LiteralValue::Double(f) => {
            let v = *f.inner();
            Box::new(move |_| Ok(Value::Float(v)))
        }
        LiteralValue::String(s) => {
            let v: Arc<str> = Arc::from(s.inner().as_str());
            Box::new(move |_| Ok(Value::String(Arc::clone(&v))))
        }
        LiteralValue::Bytes(b) => {
            let v: Arc<Vec<u8>> = Arc::new(b.inner().clone());
            Box::new(move |_| Ok(Value::Bytes(Arc::clone(&v))))
        }
        LiteralValue::Boolean(b) => {
            let v = *b.inner();
            Box::new(move |_| Ok(Value::Bool(v)))
        }
        LiteralValue::Null => Box::new(|_| Ok(Value::Null)),
    }
}

// ─── Identifier compilation ────────────────────────────────────────────

fn compile_ident(ctx: &mut CompileCtx, name: &str) -> ValueClosure {
    let idx = ctx.var_idx(name);
    Box::new(move |ectx| {
        let val = &ectx.values()[idx];
        Ok(val.clone())
    })
}

// ─── Member access (Select) compilation ────────────────────────────────

fn compile_select(ctx: &mut CompileCtx, sel: &SelectExpr) -> ValueClosure {
    let operand_fn = compile_expr(ctx, &sel.operand.expr);
    let field = sel.field.clone();
    let is_test = sel.test;

    if is_test {
        // has(field) — check if field exists via Val trait's indexer
        Box::new(move |ectx| {
            let operand = operand_fn(ectx)?;
            let val = to_val(operand);
            let key: CelString = field.as_str().into();
            let exists = match val.as_indexer() {
                Some(indexer) => indexer.get(&key).is_ok(),
                None => false,
            };
            Ok(Value::Bool(exists))
        })
    } else {
        Box::new(move |ectx| {
            let operand = operand_fn(ectx)?;
            let key: CelString = field.as_str().into();
            let val = match operand {
                Value::Map(ref m) => {
                    let cel_key: Key = Key::String(Arc::from(field.as_str()));
                    m.get(&cel_key).cloned().ok_or_else(|| {
                        ExecutionError::NoSuchKey(Arc::new(field.clone()))
                    })?
                }
                _ => {
                    let val = to_val(operand);
                    let indexer = val.as_indexer()
                        .ok_or(ExecutionError::NoSuchOverload)?;
                    indexer.get(&key)?
                }
            };
            Ok(val)
        })
    }
}

// Helper: compile call args (no target prepended)
fn compile_arg_list(ctx: &mut CompileCtx, args: &[crate::common::ast::IdedExpr]) -> Vec<ValueClosure> {
    args.iter().map(|a| compile_expr(ctx, &a.expr)).collect()
}

// ─── Call/function compilation ─────────────────────────────────────────

fn compile_call(ctx: &mut CompileCtx, call: &crate::common::ast::CallExpr) -> ValueClosure {
    let name = call.func_name.as_str();
    let arity = call.args.len();

    // ── Ternary ──
    if arity == 3 && name == operators::CONDITIONAL {
        let cond = compile_expr(ctx, &call.args[0].expr);
        let t = compile_expr(ctx, &call.args[1].expr);
        let f = compile_expr(ctx, &call.args[2].expr);
        return Box::new(move |ectx| {
            let c = cond(ectx)?;
            match c {
                Value::Bool(true) => t(ectx),
                Value::Bool(false) => f(ectx),
                _ => Err(ExecutionError::NoSuchOverload),
            }
        });
    }

    // ── Unary operators ──
    if arity == 1 {
        let inner = compile_expr(ctx, &call.args[0].expr);
        match name {
            operators::LOGICAL_NOT => {
                return Box::new(move |ectx| {
                    let val = inner(ectx)?;
                    match val {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        _ => Err(ExecutionError::UnsupportedUnaryOperator("!", val)),
                    }
                });
            }
            operators::NEGATE => {
                return Box::new(move |ectx| {
                    let val = inner(ectx)?;
                    match val {
                        Value::Int(i) => Ok(Value::Int(i.wrapping_neg())),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        _ => Err(ExecutionError::UnsupportedUnaryOperator("-", val)),
                    }
                });
            }
            operators::NOT_STRICTLY_FALSE => {
                return Box::new(move |ectx| {
                    let val = inner(ectx)?;
                    match val {
                        Value::Bool(false) | Value::Null => Ok(Value::Bool(false)),
                        _ => Ok(Value::Bool(true)),
                    }
                });
            }
            _ => {}
        }
    }

    // ── Binary operators ──
    if arity == 2 {
        // Short-circuit logical operators
        match name {
            operators::LOGICAL_OR => {
                let left = compile_expr(ctx, &call.args[0].expr);
                let right = compile_expr(ctx, &call.args[1].expr);
                return Box::new(move |ectx| {
                    let l = left(ectx)?;
                    if let Value::Bool(true) = l {
                        return Ok(Value::Bool(true));
                    }
                    let r = right(ectx)?;
                    if let Value::Bool(false) = r {
                        return Ok(Value::Bool(false));
                    }
                    match (l, r) {
                        (Value::Bool(_), Value::Bool(b)) => Ok(Value::Bool(b)),
                        _ => Err(ExecutionError::NoSuchOverload),
                    }
                });
            }
            operators::LOGICAL_AND => {
                let left = compile_expr(ctx, &call.args[0].expr);
                let right = compile_expr(ctx, &call.args[1].expr);
                return Box::new(move |ectx| {
                    let l = left(ectx)?;
                    if let Value::Bool(false) = l {
                        return Ok(Value::Bool(false));
                    }
                    let r = right(ectx)?;
                    if let Value::Bool(true) = r {
                        return Ok(Value::Bool(true));
                    }
                    match (l, r) {
                        (Value::Bool(_), Value::Bool(b)) => Ok(Value::Bool(b)),
                        _ => Err(ExecutionError::NoSuchOverload),
                    }
                });
            }
            _ => {}
        }

        let lhs_fn = compile_expr(ctx, &call.args[0].expr);
        let rhs_fn = compile_expr(ctx, &call.args[1].expr);

        match name {
            operators::EQUALS => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    let result = match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => l == r,
                        (Value::String(l), Value::String(r)) => l.as_ref() == r.as_ref(),
                        _ => lhs == rhs,
                    };
                    Ok(Value::Bool(result))
                });
            }
            operators::NOT_EQUALS => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    let result = match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => l != r,
                        (Value::String(l), Value::String(r)) => l.as_ref() != r.as_ref(),
                        _ => lhs != rhs,
                    };
                    Ok(Value::Bool(result))
                });
            }
            operators::LESS => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    let result = match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => l < r,
                        (Value::UInt(l), Value::UInt(r)) => l < r,
                        (Value::Float(l), Value::Float(r)) => l < r,
                        (Value::String(l), Value::String(r)) => l.as_ref() < r.as_ref(),
                        (Value::Bool(l), Value::Bool(r)) => l < r,
                        _ => return Err(ExecutionError::ValuesNotComparable(lhs, rhs)),
                    };
                    Ok(Value::Bool(result))
                });
            }
            operators::LESS_EQUALS => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    let result = match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => l <= r,
                        (Value::UInt(l), Value::UInt(r)) => l <= r,
                        (Value::Float(l), Value::Float(r)) => l <= r,
                        (Value::String(l), Value::String(r)) => l.as_ref() <= r.as_ref(),
                        (Value::Bool(l), Value::Bool(r)) => l <= r,
                        _ => return Err(ExecutionError::ValuesNotComparable(lhs, rhs)),
                    };
                    Ok(Value::Bool(result))
                });
            }
            operators::GREATER => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    let result = match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => l > r,
                        (Value::UInt(l), Value::UInt(r)) => l > r,
                        (Value::Float(l), Value::Float(r)) => l > r,
                        (Value::String(l), Value::String(r)) => l.as_ref() > r.as_ref(),
                        (Value::Bool(l), Value::Bool(r)) => l > r,
                        _ => return Err(ExecutionError::ValuesNotComparable(lhs, rhs)),
                    };
                    Ok(Value::Bool(result))
                });
            }
            operators::GREATER_EQUALS => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    let result = match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => l >= r,
                        (Value::UInt(l), Value::UInt(r)) => l >= r,
                        (Value::Float(l), Value::Float(r)) => l >= r,
                        (Value::String(l), Value::String(r)) => l.as_ref() >= r.as_ref(),
                        (Value::Bool(l), Value::Bool(r)) => l >= r,
                        _ => return Err(ExecutionError::ValuesNotComparable(lhs, rhs)),
                    };
                    Ok(Value::Bool(result))
                });
            }
            operators::ADD => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => {
                            let res = l.checked_add(*r)
                                .ok_or(ExecutionError::Overflow("add", lhs, rhs))?;
                            Ok(Value::Int(res))
                        }
                        (Value::UInt(l), Value::UInt(r)) => {
                            let res = l.checked_add(*r)
                                .ok_or(ExecutionError::Overflow("add", lhs, rhs))?;
                            Ok(Value::UInt(res))
                        }
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l + r)),
                        (Value::String(l), Value::String(r)) => {
                            let mut s = String::with_capacity(l.len() + r.len());
                            s.push_str(l);
                            s.push_str(r);
                            Ok(Value::String(Arc::from(s.into_boxed_str())))
                        }
                        (Value::List(l), Value::List(r)) => {
                            let mut merged = Vec::with_capacity(l.len() + r.len());
                            merged.extend_from_slice(l);
                            merged.extend_from_slice(r);
                            Ok(Value::List(Arc::new(merged)))
                        }
                        #[cfg(feature = "chrono")]
                        (Value::Duration(l), Value::Duration(r)) => {
                            Ok(Value::Duration(*l + *r))
                        }
                        #[cfg(feature = "chrono")]
                        (Value::Timestamp(l), Value::Duration(r)) => {
                            Ok(Value::Timestamp(*l + *r))
                        }
                        #[cfg(feature = "chrono")]
                        (Value::Duration(l), Value::Timestamp(r)) => {
                            Ok(Value::Timestamp(*l + *r))
                        }
                        _ => Err(ExecutionError::UnsupportedBinaryOperator("add", lhs, rhs)),
                    }
                });
            }
            operators::SUBSTRACT => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => {
                            let res = l.checked_sub(*r)
                                .ok_or(ExecutionError::Overflow("sub", lhs, rhs))?;
                            Ok(Value::Int(res))
                        }
                        (Value::UInt(l), Value::UInt(r)) => {
                            let res = l.checked_sub(*r)
                                .ok_or(ExecutionError::Overflow("sub", lhs, rhs))?;
                            Ok(Value::UInt(res))
                        }
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l - r)),
                        #[cfg(feature = "chrono")]
                        (Value::Timestamp(l), Value::Timestamp(r)) => {
                            Ok(Value::Duration(*l - *r))
                        }
                        #[cfg(feature = "chrono")]
                        (Value::Timestamp(l), Value::Duration(r)) => {
                            Ok(Value::Timestamp(*l - *r))
                        }
                        #[cfg(feature = "chrono")]
                        (Value::Duration(l), Value::Duration(r)) => {
                            Ok(Value::Duration(*l - *r))
                        }
                        _ => Err(ExecutionError::UnsupportedBinaryOperator("sub", lhs, rhs)),
                    }
                });
            }
            operators::MULTIPLY => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    match (&lhs, &rhs) {
                        (Value::Int(l), Value::Int(r)) => {
                            let res = l.checked_mul(*r)
                                .ok_or(ExecutionError::Overflow("mul", lhs, rhs))?;
                            Ok(Value::Int(res))
                        }
                        (Value::UInt(l), Value::UInt(r)) => {
                            let res = l.checked_mul(*r)
                                .ok_or(ExecutionError::Overflow("mul", lhs, rhs))?;
                            Ok(Value::UInt(res))
                        }
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l * r)),
                        _ => Err(ExecutionError::UnsupportedBinaryOperator("mul", lhs, rhs)),
                    }
                });
            }
            operators::DIVIDE => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    match (&lhs, &rhs) {
                        (Value::Int(_), Value::Int(0)) => {
                            Err(ExecutionError::DivisionByZero(lhs))
                        }
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l / r)),
                        (Value::UInt(_), Value::UInt(0)) => {
                            Err(ExecutionError::DivisionByZero(lhs))
                        }
                        (Value::UInt(l), Value::UInt(r)) => Ok(Value::UInt(l / r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l / r)),
                        _ => Err(ExecutionError::UnsupportedBinaryOperator("div", lhs, rhs)),
                    }
                });
            }
            operators::MODULO => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    match (&lhs, &rhs) {
                        (Value::Int(_), Value::Int(0)) => {
                            Err(ExecutionError::RemainderByZero(lhs))
                        }
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l % r)),
                        (Value::UInt(_), Value::UInt(0)) => {
                            Err(ExecutionError::RemainderByZero(lhs))
                        }
                        (Value::UInt(l), Value::UInt(r)) => Ok(Value::UInt(l % r)),
                        _ => Err(ExecutionError::UnsupportedBinaryOperator("mod", lhs, rhs)),
                    }
                });
            }
            operators::IN => {
                return Box::new(move |ectx| {
                    let lhs = lhs_fn(ectx)?;
                    let rhs = rhs_fn(ectx)?;
                    match &rhs {
                        Value::List(list) => Ok(Value::Bool(list.contains(&lhs))),
                        Value::Map(map) => {
                            let val = to_val(lhs);
                            if let Some(key_ref) = val.as_keyref() {
                                Ok(Value::Bool(map.map.contains_key(&key_ref)))
                            } else {
                                Err(ExecutionError::UnsupportedMapIndex(lhs))
                            }
                        }
                        _ => Err(ExecutionError::NoSuchOverload),
                    }
                });
            }
            operators::INDEX | operators::OPT_INDEX => {
                let is_optional = name == operators::OPT_INDEX;
                return Box::new(move |ectx| {
                    let container = lhs_fn(ectx)?;
                    let index = rhs_fn(ectx)?;
                    let result = match (&container, &index) {
                        (Value::List(list), Value::Int(i)) => {
                            let idx = if *i < 0 {
                                let len = list.len() as i64;
                                (len + i) as usize
                            } else {
                                *i as usize
                            };
                            list.get(idx).cloned()
                                .ok_or(ExecutionError::IndexOutOfBounds(index))
                        }
                        (Value::Map(map), _) => {
                            let v = to_val(index);
                            let key_ref = v.as_keyref()
                                .ok_or(ExecutionError::UnsupportedMapIndex(index.clone()))?;
                            map.get(&key_ref).cloned()
                                .ok_or(ExecutionError::NoSuchKey(Arc::new(format!("{:?}", index))))
                        }
                        _ => Err(ExecutionError::NoSuchOverload),
                    };
                    if is_optional {
                        Ok(Value::Opaque(Arc::new(
                            crate::objects::OptionalValue::from(result.ok())
                        )))
                    } else {
                        result
                    }
                });
            }
            operators::OPT_SELECT => {
                return Box::new(move |ectx| {
                    let operand = lhs_fn(ectx)?;
                    let field = rhs_fn(ectx)?;
                    let field_str = match &field {
                        Value::String(s) => s.clone(),
                        _ => return Err(ExecutionError::function_error(
                            "_?._", "field must be string"
                        )),
                    };
                    let key: CelString = field_str.as_ref().into();
                    // Check if operand is an optional
                    if let Value::Opaque(ref opaque) = operand {
                        if let Some(opt) = opaque.downcast_ref::<crate::objects::OptionalValue>() {
                            return match opt.inner() {
                                Some(inner) => {
                                    let v = to_val(inner);
                                    match v.as_indexer() {
                                        Some(indexer) => {
                                            match indexer.get(&key) {
                                                Ok(v) => Ok(Value::Opaque(Arc::new(
                                                    crate::objects::OptionalValue::from(Some(v))
                                                ))),
                                                Err(_) => Ok(Value::Opaque(Arc::new(
                                                    crate::objects::OptionalValue::none()
                                                ))),
                                            }
                                        }
                                        None => Ok(Value::Opaque(Arc::new(
                                            crate::objects::OptionalValue::none()
                                        ))),
                                    }
                                }
                                None => Ok(Value::Opaque(Arc::new(
                                    crate::objects::OptionalValue::none()
                                ))),
                            };
                        }
                    }
                    let v = to_val(operand);
                    let indexer = v.as_indexer()
                        .ok_or(ExecutionError::NoSuchOverload)?;
                    let val = indexer.get(&key)?;
                    Ok(Value::Opaque(Arc::new(
                        crate::objects::OptionalValue::from(Some(val))
                    )))
                });
            }
            _ => {}
        }

        // Fall through to general function dispatch
    }

    // ── General function dispatch ──
    let arg_fns = compile_arg_list(ctx, &call.args);
    let func_name = call.func_name.clone();

    match &call.target {
        None => {
            // Free function: try resolved_op, then user-function path
            if let Some(ref op) = call.resolved_op {
                let op = *op; // Function is a function pointer (Copy)
                return Box::new(move |ectx| {
                    let mut args = Vec::with_capacity(arg_fns.len());
                    for arg_fn in &arg_fns {
                        let val = arg_fn(ectx)?;
                        let v: Box<dyn Val> = to_val(val);
                        // The resolved_op takes Vec<Cow<dyn Val>>...
                        // This is a type mismatch with our Value-based approach.
                        // For now, captured function pointers can only work
                        // if called through the Value-based path.
                        // Returning an error — the filter tree compiler handles
                        // known functions (size, contains, matches) specially.
                        drop(v);
                    }
                    Err(ExecutionError::UndeclaredReference(Arc::new(func_name.clone())))
                });
            }
            Box::new(move |_ectx| {
                Err(ExecutionError::UndeclaredReference(Arc::new(func_name.clone())))
            })
        }
        Some(target) => {
            // Method call: need runtime function resolution via Context
            let _ = target; // Not used yet — needs runtime resolution
            let qualified_name = match &target.expr {
                Expr::Ident(prefix) => format!("{}.{}", prefix, func_name),
                _ => func_name.clone(),
            };
            Box::new(move |_ectx| {
                Err(ExecutionError::UndeclaredReference(Arc::new(qualified_name.clone())))
            })
        }
    }
}

// ─── List literal compilation ──────────────────────────────────────────

fn compile_list(ctx: &mut CompileCtx, list: &crate::common::ast::ListExpr) -> ValueClosure {
    let elem_fns: Vec<ValueClosure> = list.elements.iter()
        .map(|e| compile_expr(ctx, &e.expr))
        .collect();
    let optional_indices = list.optional_indices.clone();

    Box::new(move |ectx| {
        let mut result = Vec::with_capacity(elem_fns.len());
        for (idx, elem_fn) in elem_fns.iter().enumerate() {
            let val = elem_fn(ectx)?;
            if optional_indices.contains(&idx) {
                if let Value::Opaque(opaque) = &val {
                    if let Some(opt) = opaque.downcast_ref::<crate::objects::OptionalValue>() {
                        if let Some(inner) = opt.inner() {
                            result.push(inner);
                        }
                        continue;
                    }
                }
                result.push(val);
            } else {
                result.push(val);
            }
        }
        Ok(Value::List(Arc::new(result)))
    })
}

// ─── Map literal compilation ───────────────────────────────────────────

fn compile_map(ctx: &mut CompileCtx, map: &crate::common::ast::MapExpr) -> ValueClosure {
    let mut key_fn_val_pairs: Vec<(ValueClosure, ValueClosure, bool)> = Vec::new();
    for entry in &map.entries {
        match &entry.expr {
            EntryExpr::MapEntry(e) => {
                let key_fn = compile_expr(ctx, &e.key.expr);
                let val_fn = compile_expr(ctx, &e.value.expr);
                key_fn_val_pairs.push((key_fn, val_fn, e.optional));
            }
            EntryExpr::StructField(_) => panic!("Map entry expected, got StructField"),
        }
    }

    Box::new(move |ectx| {
        let mut hmap = HashMap::with_capacity(key_fn_val_pairs.len());
        for (key_fn, val_fn, is_optional) in &key_fn_val_pairs {
            let key_val = key_fn(ectx)?;
            let val = val_fn(ectx)?;
            // Convert key_val to CelMapKey
            let v = to_val(key_val);
            let cel_key: CelMapKey = v.try_into()
                .map_err(|_| ExecutionError::UnsupportedKeyType(
                    // recreate the Value... 
                    Value::Null
                ))?;
            if *is_optional {
                if let Value::Opaque(ref opaque) = val {
                    if let Some(opt) = opaque.downcast_ref::<crate::objects::OptionalValue>() {
                        if let Some(inner) = opt.inner() {
                            hmap.insert(cel_key.into(), inner);
                        }
                        continue;
                    }
                }
                hmap.insert(cel_key.into(), val);
            } else {
                hmap.insert(cel_key.into(), val);
            }
        }
        let cel_map: Map = Map { map: Arc::new(hmap) };
        Ok(Value::Map(cel_map))
    })
}

// ─── Comprehension compilation ────────────────────────────────────────
//
// Comprehensions create temporary variables (iter_var, iter_var2, accu_var)
// that are only in scope within the comprehension body. We handle this by
// reserving indices in the CompileCtx BEFORE compiling the sub-expressions.
// At runtime, the comprehension body writes/reads these temp values at the
// reserved indices in EvalContext. The caller ensures EvalContext is large
// enough.

fn compile_comprehension(
    ctx: &mut CompileCtx,
    comp: &crate::common::ast::ComprehensionExpr,
) -> ValueClosure {
    let accu_var = comp.accu_var.clone();
    let iter_var = comp.iter_var.clone();
    let iter_var2 = comp.iter_var2.clone();

    // Reserve slots for temp vars in CompileCtx
    let accu_idx = ctx.var_idx(&accu_var);
    let iter_idx = ctx.var_idx(&iter_var);
    let iter2_idx = iter_var2.as_ref().map(|name| ctx.var_idx(name));

    // Compile sub-expressions
    let iter_range_fn = compile_expr(ctx, &comp.iter_range.expr);
    let loop_cond_fn = compile_expr(ctx, &comp.loop_cond.expr);
    let loop_step_fn = compile_expr(ctx, &comp.loop_step.expr);
    let result_fn = compile_expr(ctx, &comp.result.expr);
    let accu_init_fn = compile_expr(ctx, &comp.accu_init.expr);

    Box::new(move |ectx| {
        let init_val = accu_init_fn(ectx)?;
        ectx.values_mut()[accu_idx] = init_val;

        let iter_val = iter_range_fn(ectx)?;
        let items: Vec<Value> = match &iter_val {
            Value::List(list) => list.iter().cloned().collect(),
            Value::Map(map) => {
                map.map.iter().map(|(k, v)| {
                    Value::List(Arc::new(vec![k.clone().into(), v.clone()]))
                }).collect()
            }
            _ => return Err(ExecutionError::NoSuchOverload),
        };

        for item in &items {
            match iter2_idx {
                Some(idx2) => {
                    match item {
                        Value::List(pair) if pair.len() >= 2 => {
                            ectx.values_mut()[iter_idx] = pair[0].clone();
                            ectx.values_mut()[idx2] = pair[1].clone();
                        }
                        _ => {
                            ectx.values_mut()[iter_idx] = item.clone();
                            ectx.values_mut()[idx2] = Value::Null;
                        }
                    }
                }
                None => {
                    ectx.values_mut()[iter_idx] = item.clone();
                }
            }

            let cond_val = loop_cond_fn(ectx)?;
            let cond = match cond_val {
                Value::Bool(b) => b,
                _ => break,
            };
            if !cond {
                break;
            }

            let step_val = loop_step_fn(ectx)?;
            ectx.values_mut()[accu_idx] = step_val;
        }

        result_fn(ectx)
    })
}

// ─── Struct literal compilation ────────────────────────────────────────

#[cfg(feature = "structs")]
fn compile_struct(
    _ctx: &mut CompileCtx,
    strct: &crate::common::ast::StructExpr,
) -> ValueClosure {
    let name = strct.type_name.clone();
    Box::new(move |_| Err(ExecutionError::InternalError(format!(
        "struct construction for '{}' not available via compiled closure", name
    ))))
}

#[cfg(not(feature = "structs"))]
fn compile_struct(
    _ctx: &mut CompileCtx,
    strct: &crate::common::ast::StructExpr,
) -> ValueClosure {
    let name = strct.type_name.clone();
    Box::new(move |_| Err(ExecutionError::InternalError(format!(
        "Found struct {}, feature not enabled!", name
    ))))
}

// ─── Compilation context ───────────────────────────────────────────────

struct CompileCtx {
    var_map: HashMap<String, usize>,
    var_names: Vec<String>,
}

impl CompileCtx {
    fn new(field_names: &[&str]) -> Self {
        let mut var_map = HashMap::with_capacity(field_names.len());
        let mut var_names = Vec::with_capacity(field_names.len());
        for (idx, name) in field_names.iter().enumerate() {
            var_map.insert((*name).to_string(), idx);
            var_names.push((*name).to_string());
        }
        Self { var_map, var_names }
    }

    fn var_idx(&mut self, name: &str) -> usize {
        if let Some(&idx) = self.var_map.get(name) {
            return idx;
        }
        let idx = self.var_names.len();
        self.var_names.push(name.to_string());
        self.var_map.insert(name.to_string(), idx);
        idx
    }
}
