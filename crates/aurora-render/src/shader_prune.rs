//! Dead code taken out of a shader module before a driver sees it.
//!
//! The scene's shaders switch whole paths with constants (`TRACE_PATH`,
//! `SHADOW_PATH`, `SOFT_PATH` of common.wgsl, set by
//! `renderer::common_shader_for`). naga keeps every `if` whose condition is
//! a constant, the branch that can never run with it, and the functions only
//! that branch calls: removing them is left to each driver's compiler, which
//! must first read and translate all of it. [`prune`] does that removal on
//! naga's own form of the module, for every backend alike:
//!
//! - a value is followed through the constants, the operators, a vector's
//!   components, the local variables (the ones naga makes for `&&` and `||`
//!   included) and the functions that return the same value whatever they
//!   are given;
//! - an `if` whose condition is then known is replaced by the branch taken,
//!   and what follows a `return` in a block is dropped;
//! - a call to a function that only returns a known value is replaced by
//!   that value;
//! - the values named in the code removed (`let shade = traced(..)`) lose
//!   their name: a name alone would keep them, and what they read, in the
//!   module.
//!
//! What is left unused (functions, global variables, types) is not removed
//! here: naga compacts the module for each pipeline's entry point before it
//! translates it (`process_overrides`), and a compaction of the whole module
//! would take the pipeline constants no code reads any more, which a
//! pipeline that sets one is then refused for.
//!
//! A pipeline's own constants (`override`) are followed the same way when
//! their values are given ([`prune_given`]): pipeline_fold.rs compiles the
//! main view's scene pipelines with the frame's switches as constants of the
//! fragment stage, which naga resolves only once the module is made; their
//! set's fragment module is made here without the code those switches turn
//! off ([`folded_module`]). The constants stay in the module: the pipelines
//! still set them, for the reads this pass does not follow.
//!
//! Nothing is computed differently: only code that could not run, or whose
//! result is known before the shader runs, is removed. Floating point
//! arithmetic is not folded (comparisons of two known numbers are), so that
//! no rounding moves from the graphics card to this code.

use naga::{BinaryOperator, Block, Expression, Function, Handle, Literal, LocalVariable, Statement, UnaryOperator};

/// What a run of [`prune`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// `if` statements replaced by the branch taken.
    pub branches: u32,
    /// Calls replaced by the value they return.
    pub calls: u32,
    /// Expressions replaced by their value.
    pub values: u32,
    /// Statements dropped after a `return`, a `discard`, a `break` or a
    /// `continue`.
    pub unreachable: u32,
}

impl Stats {
    /// Whether anything was removed.
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// A value known before the shader runs.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    Scalar(Literal),
    /// A vector: each component, known or not.
    Vector(Vec<Option<Literal>>),
}

impl Val {
    fn scalar(&self) -> Option<Literal> {
        match self {
            Val::Scalar(l) => Some(*l),
            Val::Vector(_) => None,
        }
    }
}

/// What a caller may assume of a function.
#[derive(Clone, Debug, Default)]
struct Summary {
    /// It writes nothing outside its own variables, never discards and
    /// always returns: a call whose result is not needed can go.
    pure: bool,
    /// What it returns, whatever its arguments.
    ret: Option<Val>,
    /// The type of what it returns.
    result: Option<Handle<naga::Type>>,
}

/// The module's parts a function's values are read from.
struct Globals<'a> {
    types: &'a naga::UniqueArena<naga::Type>,
    constants: &'a naga::Arena<naga::Constant>,
    expressions: &'a naga::Arena<Expression>,
    overrides: &'a naga::Arena<naga::Override>,
    /// The pipeline constants whose values are known, by name.
    given: &'a [(&'a str, f64)],
}

impl Globals<'_> {
    fn zero(&self, ty: Handle<naga::Type>) -> Option<Val> {
        match self.types[ty].inner {
            naga::TypeInner::Scalar(scalar) => zero_of(scalar).map(Val::Scalar),
            naga::TypeInner::Vector { size, scalar } => zero_of(scalar).map(|zero| Val::Vector(vec![Some(zero); size as usize])),
            _ => None,
        }
    }

    fn vector_size(&self, ty: Handle<naga::Type>) -> Option<usize> {
        match self.types[ty].inner {
            naga::TypeInner::Vector { size, .. } => Some(size as usize),
            _ => None,
        }
    }

    /// The value its pipelines give a pipeline constant, when it is one of
    /// the given ones.
    fn given(&self, handle: Handle<naga::Override>) -> Option<Val> {
        let constant = &self.overrides[handle];
        // (one with an id is set by its id)
        if constant.id.is_some() {
            return None;
        }
        let name = constant.name.as_deref()?;
        let value = self.given.iter().find(|(given, _)| *given == name)?.1;
        match self.types[constant.ty].inner {
            naga::TypeInner::Scalar(scalar) => given_literal(value, scalar).map(Val::Scalar),
            _ => None,
        }
    }

    /// A constant's value (the global expressions are evaluated already).
    fn value(&self, handle: Handle<Expression>) -> Option<Val> {
        match self.expressions[handle] {
            Expression::Literal(literal) => Some(Val::Scalar(literal)),
            Expression::Constant(constant) => self.value(self.constants[constant].init),
            Expression::ZeroValue(ty) => self.zero(ty),
            Expression::Compose { ty, ref components } => {
                let size = self.vector_size(ty)?;
                let parts = components.iter().map(|c| self.value(*c)).collect::<Vec<_>>();
                composed(size, &parts)
            }
            Expression::Splat { size, value } => {
                let value = self.value(value)?.scalar()?;
                Some(Val::Vector(vec![Some(value); size as usize]))
            }
            _ => None,
        }
    }
}

/// The number a pipeline gives one of its constants, as naga reads it
/// (`map_value_to_literal`, back/pipeline_constants.rs): what the shader
/// would hold. None for a number naga refuses, or a type not followed here.
fn given_literal(value: f64, scalar: naga::Scalar) -> Option<Literal> {
    match (scalar.kind, scalar.width) {
        (naga::ScalarKind::Bool, _) => Some(Literal::Bool(value != 0.0 && !value.is_nan())),
        (naga::ScalarKind::Uint, 4) => {
            let value = value.trunc();
            (value.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&value)).then_some(Literal::U32(value as u32))
        }
        (naga::ScalarKind::Sint, 4) => {
            let value = value.trunc();
            (value.is_finite() && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value)).then_some(Literal::I32(value as i32))
        }
        (naga::ScalarKind::Float, 4) => {
            let narrow = value as f32;
            (value.is_finite() && narrow.is_finite()).then_some(Literal::F32(narrow))
        }
        _ => None,
    }
}

fn zero_of(scalar: naga::Scalar) -> Option<Literal> {
    match (scalar.kind, scalar.width) {
        (naga::ScalarKind::Bool, _) => Some(Literal::Bool(false)),
        (naga::ScalarKind::Uint, 4) => Some(Literal::U32(0)),
        (naga::ScalarKind::Sint, 4) => Some(Literal::I32(0)),
        (naga::ScalarKind::Float, 4) => Some(Literal::F32(0.0)),
        _ => None,
    }
}

/// A vector of `size` components made of `parts`, each a scalar or a vector
/// when known. An unknown part is one component when the parts are as many
/// as the components; otherwise its width is not known here, and neither is
/// the vector.
fn composed(size: usize, parts: &[Option<Val>]) -> Option<Val> {
    let mut out = Vec::with_capacity(size);
    for part in parts {
        match part {
            Some(Val::Scalar(l)) => out.push(Some(*l)),
            Some(Val::Vector(v)) => out.extend(v.iter().copied()),
            None if parts.len() == size => out.push(None),
            None => return None,
        }
    }
    (out.len() == size && out.iter().any(Option::is_some)).then_some(Val::Vector(out))
}

fn unary(op: UnaryOperator, value: Literal) -> Option<Literal> {
    Some(match (op, value) {
        (UnaryOperator::LogicalNot, Literal::Bool(b)) => Literal::Bool(!b),
        (UnaryOperator::BitwiseNot, Literal::U32(v)) => Literal::U32(!v),
        (UnaryOperator::BitwiseNot, Literal::I32(v)) => Literal::I32(!v),
        (UnaryOperator::Negate, Literal::I32(v)) => Literal::I32(v.wrapping_neg()),
        (UnaryOperator::Negate, Literal::F32(v)) => Literal::F32(-v),
        _ => return None,
    })
}

fn compared<T: PartialOrd>(op: BinaryOperator, a: T, b: T) -> Option<Literal> {
    Some(Literal::Bool(match op {
        BinaryOperator::Equal => a == b,
        BinaryOperator::NotEqual => a != b,
        BinaryOperator::Less => a < b,
        BinaryOperator::LessEqual => a <= b,
        BinaryOperator::Greater => a > b,
        BinaryOperator::GreaterEqual => a >= b,
        _ => return None,
    }))
}

/// The operators whose result is the same computed here and on a graphics
/// card: the integers' and booleans' (but the divisions, whose zero and
/// overflow cases are the card's own), and the comparisons of two numbers.
fn binary(op: BinaryOperator, left: Literal, right: Literal) -> Option<Literal> {
    use BinaryOperator as B;
    match (left, right) {
        (Literal::Bool(a), Literal::Bool(b)) => Some(Literal::Bool(match op {
            B::LogicalAnd | B::And => a && b,
            B::LogicalOr | B::InclusiveOr => a || b,
            B::ExclusiveOr | B::NotEqual => a != b,
            B::Equal => a == b,
            _ => return None,
        })),
        (Literal::U32(a), Literal::U32(b)) => Some(Literal::U32(match op {
            B::Add => a.wrapping_add(b),
            B::Subtract => a.wrapping_sub(b),
            B::Multiply => a.wrapping_mul(b),
            B::And => a & b,
            B::InclusiveOr => a | b,
            B::ExclusiveOr => a ^ b,
            B::ShiftLeft if b < 32 => a << b,
            B::ShiftRight if b < 32 => a >> b,
            _ => return compared(op, a, b),
        })),
        (Literal::I32(a), Literal::I32(b)) => Some(Literal::I32(match op {
            B::Add => a.wrapping_add(b),
            B::Subtract => a.wrapping_sub(b),
            B::Multiply => a.wrapping_mul(b),
            B::And => a & b,
            B::InclusiveOr => a | b,
            B::ExclusiveOr => a ^ b,
            _ => return compared(op, a, b),
        })),
        (Literal::F32(a), Literal::F32(b)) => compared(op, a, b),
        _ => None,
    }
}

/// A conversion between the 32-bit numbers and the booleans, where it is
/// exact: not from a float, nor to a float from an integer it cannot hold.
fn converted(value: Literal, kind: naga::ScalarKind, width: naga::Bytes) -> Option<Literal> {
    use naga::ScalarKind as K;
    const EXACT: u32 = 1 << 24;
    Some(match (value, kind) {
        (Literal::Bool(b), K::Bool) => Literal::Bool(b),
        (Literal::Bool(b), K::Uint) if width == 4 => Literal::U32(u32::from(b)),
        (Literal::Bool(b), K::Sint) if width == 4 => Literal::I32(i32::from(b)),
        (Literal::Bool(b), K::Float) if width == 4 => Literal::F32(if b { 1.0 } else { 0.0 }),
        (Literal::U32(v), K::Bool) => Literal::Bool(v != 0),
        (Literal::U32(v), K::Uint) if width == 4 => Literal::U32(v),
        (Literal::U32(v), K::Sint) if width == 4 => Literal::I32(v.cast_signed()),
        (Literal::U32(v), K::Float) if width == 4 && v <= EXACT => Literal::F32(v as f32),
        (Literal::I32(v), K::Bool) => Literal::Bool(v != 0),
        (Literal::I32(v), K::Sint) if width == 4 => Literal::I32(v),
        (Literal::I32(v), K::Uint) if width == 4 => Literal::U32(v.cast_unsigned()),
        (Literal::I32(v), K::Float) if width == 4 && v.unsigned_abs() <= EXACT => Literal::F32(v as f32),
        (Literal::F32(v), K::Float) if width == 4 => Literal::F32(v),
        _ => return None,
    })
}

/// One function being pruned.
struct Pass<'a> {
    globals: &'a Globals<'a>,
    summaries: &'a [Summary],
    expressions: &'a mut naga::Arena<Expression>,
    /// What each expression is known to be, once looked at.
    known: Vec<Option<Val>>,
    /// The expressions looked at (a `Load` is looked at where it is
    /// emitted, with the variables as they are there).
    seen: Vec<bool>,
    /// What each local variable holds at the statement being walked.
    state: Vec<Option<Literal>>,
    /// The expressions a statement that is kept emits or gives.
    live: Vec<bool>,
    returns: u32,
    last_return: Option<Handle<Expression>>,
    impure: bool,
    stats: Stats,
}

impl Pass<'_> {
    /// The local variable an expression points into, if it does.
    fn local(&self, mut pointer: Handle<Expression>) -> Option<(Handle<LocalVariable>, bool)> {
        let mut whole = true;
        loop {
            match self.expressions[pointer] {
                Expression::LocalVariable(v) => return Some((v, whole)),
                Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => {
                    whole = false;
                    pointer = base;
                }
                _ => return None,
            }
        }
    }

    /// What an expression is known to be. One emitted by a statement is
    /// known only once that statement was walked.
    fn value(&mut self, handle: Handle<Expression>) -> Option<Val> {
        let n = handle.index();
        if !self.seen[n] && self.expressions[handle].needs_pre_emit() {
            self.seen[n] = true;
            self.known[n] = self.compute(handle);
        }
        self.known[n].clone()
    }

    fn scalar(&mut self, handle: Handle<Expression>) -> Option<Literal> {
        self.value(handle)?.scalar()
    }

    fn compute(&mut self, handle: Handle<Expression>) -> Option<Val> {
        match self.expressions[handle] {
            Expression::Literal(literal) => Some(Val::Scalar(literal)),
            Expression::Constant(constant) => self.globals.value(self.globals.constants[constant].init),
            Expression::Override(constant) => self.globals.given(constant),
            Expression::ZeroValue(ty) => self.globals.zero(ty),
            Expression::Compose { ty, ref components } => {
                let size = self.globals.vector_size(ty)?;
                let components = components.clone();
                let parts = components.into_iter().map(|c| self.value(c)).collect::<Vec<_>>();
                composed(size, &parts)
            }
            Expression::Splat { size, value } => {
                let value = self.scalar(value)?;
                Some(Val::Vector(vec![Some(value); size as usize]))
            }
            Expression::AccessIndex { base, index } => match self.value(base)? {
                Val::Vector(v) => (*v.get(index as usize)?).map(Val::Scalar),
                Val::Scalar(_) => None,
            },
            Expression::Swizzle { size, vector, pattern } => match self.value(vector)? {
                Val::Vector(v) => {
                    let out = pattern[..size as usize]
                        .iter()
                        .map(|c| v.get(*c as usize).copied().flatten())
                        .collect::<Vec<_>>();
                    out.iter().any(Option::is_some).then_some(Val::Vector(out))
                }
                Val::Scalar(_) => None,
            },
            Expression::Unary { op, expr } => unary(op, self.scalar(expr)?).map(Val::Scalar),
            Expression::Binary { op, left, right } => {
                let (left, right) = (self.scalar(left)?, self.scalar(right)?);
                binary(op, left, right).map(Val::Scalar)
            }
            Expression::Select { condition, accept, reject } => match self.scalar(condition)? {
                Literal::Bool(true) => self.value(accept),
                Literal::Bool(false) => self.value(reject),
                _ => None,
            },
            Expression::As {
                expr,
                kind,
                convert: Some(width),
            } => converted(self.scalar(expr)?, kind, width).map(Val::Scalar),
            Expression::Load { pointer } => match self.expressions[pointer] {
                Expression::LocalVariable(v) => self.state[v.index()].map(Val::Scalar),
                _ => None,
            },
            _ => None,
        }
    }

    /// Looks at an expression where a statement emits it, and writes its
    /// value in its place when it is one number or boolean.
    fn emit(&mut self, handle: Handle<Expression>) {
        let n = handle.index();
        self.seen[n] = true;
        self.known[n] = self.compute(handle);
        if let Some(Val::Scalar(literal)) = self.known[n]
            && !matches!(self.expressions[handle], Expression::Literal(_))
        {
            self.expressions[handle] = Expression::Literal(literal);
            self.stats.values += 1;
        }
    }

    /// The statements that emit `range`, without the expressions that are
    /// values now: those need no statement, and may not have one.
    fn emits(&self, range: naga::Range<Expression>, span: naga::Span, out: &mut Block) {
        let mut run: Option<(Handle<Expression>, Handle<Expression>)> = None;
        for handle in range {
            if self.expressions[handle].needs_pre_emit() {
                if let Some((first, last)) = run.take() {
                    out.push(Statement::Emit(naga::Range::new_from_bounds(first, last)), span);
                }
            } else {
                run = Some((run.map_or(handle, |(first, _)| first), handle));
            }
        }
        if let Some((first, last)) = run {
            out.push(Statement::Emit(naga::Range::new_from_bounds(first, last)), span);
        }
    }

    fn forget(&mut self) {
        self.state.iter_mut().for_each(|s| *s = None);
    }

    /// Walks a block's statements in order, and gives the block without
    /// what cannot run. `true`: the block never reaches its end.
    fn walk(&mut self, block: Block) -> (Block, bool) {
        let mut out = Block::with_capacity(block.len());
        let mut over = false;
        for (statement, span) in block.span_into_iter() {
            if over {
                self.stats.unreachable += 1;
                continue;
            }
            match statement {
                Statement::Emit(range) => {
                    for handle in range.clone() {
                        self.live[handle.index()] = true;
                        self.emit(handle);
                    }
                    self.emits(range, span, &mut out);
                }
                // (a block is only a group of statements: the variables are
                // the function's)
                Statement::Block(inner) => {
                    let (inner, ends) = self.walk(inner);
                    over = ends;
                    out.extend_block(inner);
                }
                Statement::If { condition, accept, reject } => match self.scalar(condition) {
                    Some(Literal::Bool(taken)) => {
                        self.stats.branches += 1;
                        let (inner, ends) = self.walk(if taken { accept } else { reject });
                        over = ends;
                        out.extend_block(inner);
                    }
                    _ => {
                        let before = self.state.clone();
                        let (accept, accept_ends) = self.walk(accept);
                        let after_accept = std::mem::replace(&mut self.state, before);
                        let (reject, reject_ends) = self.walk(reject);
                        match (accept_ends, reject_ends) {
                            // (the variables are what the branch that goes on left)
                            (true, _) => {}
                            (false, true) => self.state = after_accept,
                            (false, false) => {
                                for (state, other) in self.state.iter_mut().zip(after_accept) {
                                    if *state != other {
                                        *state = None;
                                    }
                                }
                            }
                        }
                        over = accept_ends && reject_ends;
                        out.push(Statement::If { condition, accept, reject }, span);
                    }
                },
                Statement::Switch { selector, cases } => {
                    // (a case's `break` leaves the switch: a case is not
                    // moved out of it; and a variable written in one case is
                    // not known in the next, nor after)
                    let cases = cases
                        .into_iter()
                        .map(|case| {
                            self.forget();
                            naga::SwitchCase {
                                body: self.walk(case.body).0,
                                ..case
                            }
                        })
                        .collect();
                    self.forget();
                    out.push(Statement::Switch { selector, cases }, span);
                }
                Statement::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    // (a loop may never end, and what a turn writes is read
                    // by the next: nothing is known at its start)
                    self.impure = true;
                    self.forget();
                    let body = self.walk(body).0;
                    self.forget();
                    let continuing = self.walk(continuing).0;
                    self.forget();
                    out.push(
                        Statement::Loop {
                            body,
                            continuing,
                            break_if,
                        },
                        span,
                    );
                }
                Statement::Return { value } => {
                    self.returns += 1;
                    self.last_return = value;
                    over = true;
                    out.push(Statement::Return { value }, span);
                }
                Statement::Kill => {
                    self.impure = true;
                    over = true;
                    out.push(Statement::Kill, span);
                }
                statement @ (Statement::Break | Statement::Continue) => {
                    over = true;
                    out.push(statement, span);
                }
                Statement::Store { pointer, value } => {
                    match self.local(pointer) {
                        Some((v, true)) => self.state[v.index()] = self.scalar(value),
                        Some((v, false)) => self.state[v.index()] = None,
                        None => self.impure = true,
                    }
                    out.push(Statement::Store { pointer, value }, span);
                }
                Statement::Call {
                    function,
                    arguments,
                    result,
                } => {
                    // (a variable handed by pointer may be written there)
                    for argument in &arguments {
                        if let Some((v, _)) = self.local(*argument) {
                            self.state[v.index()] = None;
                        }
                    }
                    let summary = &self.summaries[function.index()];
                    if !summary.pure {
                        self.impure = true;
                    }
                    let ret = summary.ret.clone();
                    let pure = summary.pure;
                    match (result, ret) {
                        (Some(result), Some(Val::Scalar(literal))) if pure => {
                            self.expressions[result] = Expression::Literal(literal);
                            self.seen[result.index()] = true;
                            self.known[result.index()] = Some(Val::Scalar(literal));
                            self.stats.calls += 1;
                        }
                        (result, ret) => {
                            if let Some(result) = result {
                                self.seen[result.index()] = true;
                                self.live[result.index()] = true;
                                self.known[result.index()] = ret;
                            }
                            out.push(
                                Statement::Call {
                                    function,
                                    arguments,
                                    result,
                                },
                                span,
                            );
                        }
                    }
                }
                // (anything else may write anywhere)
                other => {
                    if let Statement::Atomic { result: Some(result), .. } = other {
                        self.live[result.index()] = true;
                    }
                    self.impure = true;
                    self.forget();
                    out.push(other, span);
                }
            }
        }
        (out, over)
    }
}

/// Prunes one function, and says what its callers may assume of it.
fn prune_function(function: &mut Function, globals: &Globals, summaries: &[Summary], stats: &mut Stats) -> Summary {
    let count = function.expressions.len();
    let mut pass = Pass {
        globals,
        summaries,
        expressions: &mut function.expressions,
        known: vec![None; count],
        seen: vec![false; count],
        state: vec![None; function.local_variables.len()],
        live: vec![false; count],
        returns: 0,
        last_return: None,
        impure: false,
        stats: Stats::default(),
    };
    // a variable declared with a value holds it until written
    for (v, variable) in function.local_variables.iter() {
        if let Some(init) = variable.init {
            pass.state[v.index()] = pass.scalar(init);
        }
    }
    let (body, ends) = pass.walk(std::mem::take(&mut function.body));
    // one `return`, the last statement: what it gives is what the function
    // gives
    let ret = match (pass.returns, body.last(), pass.last_return) {
        (1, Some(Statement::Return { value: Some(_) }), Some(value)) if ends => pass.value(value),
        _ => None,
    };
    let summary = Summary {
        pure: !pass.impure,
        ret,
        result: function.result.as_ref().map(|result| result.ty),
    };
    stats.branches += pass.stats.branches;
    stats.calls += pass.stats.calls;
    stats.values += pass.stats.values;
    stats.unreachable += pass.stats.unreachable;
    // a name on a value of the code removed: naga keeps every named value,
    // so the name goes
    let live = pass.live;
    let expressions = &mut function.expressions;
    function.named_expressions.retain(|handle, _| {
        live[handle.index()]
            || match expressions[*handle] {
                Expression::CallResult(_) | Expression::AtomicResult { .. } => false,
                // (the other statements' results)
                Expression::WorkGroupUniformLoadResult { .. }
                | Expression::RayQueryProceedResult
                | Expression::SubgroupBallotResult
                | Expression::SubgroupOperationResult { .. } => true,
                ref expression => expression.needs_pre_emit(),
            }
    });
    // the result of a call or of an atomic operation that is gone: naga
    // takes none without its statement, so it becomes a plain value of its
    // type, which nothing kept reads
    for (handle, expression) in expressions.iter_mut() {
        if live[handle.index()] {
            continue;
        }
        let ty = match *expression {
            Expression::CallResult(callee) => summaries[callee.index()].result,
            Expression::AtomicResult { ty, .. } => Some(ty),
            _ => None,
        };
        if let Some(ty) = ty {
            *expression = Expression::ZeroValue(ty);
        }
    }
    function.body = body;
    summary
}

/// Removes from `module` the code its constants make dead (the module's
/// documentation), and says how much. The module must be a valid one, and
/// is still valid afterwards.
pub fn prune(module: &mut naga::Module) -> Stats {
    prune_given(module, &[])
}

/// [`prune`], with the pipeline constants `given` known too: the module is
/// then only for the stages of pipelines that set every one of them to
/// these values.
pub fn prune_given(module: &mut naga::Module, given: &[(&str, f64)]) -> Stats {
    let mut stats = Stats::default();
    let naga::Module {
        types,
        constants,
        overrides,
        global_expressions,
        functions,
        entry_points,
        ..
    } = module;
    let globals = Globals {
        types,
        constants,
        expressions: global_expressions,
        overrides,
        given,
    };
    // (a function calls only functions declared before it: the arena is in
    // that order)
    let mut summaries: Vec<Summary> = Vec::with_capacity(functions.len());
    for (handle, function) in functions.iter_mut() {
        debug_assert_eq!(handle.index(), summaries.len());
        let summary = prune_function(function, &globals, &summaries, &mut stats);
        summaries.push(summary);
    }
    for entry in entry_points.iter_mut() {
        prune_function(&mut entry.function, &globals, &summaries, &mut stats);
    }
    stats
}

/// `AURORA_SHADER_PRUNE` (docs/TESTING.md).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Mode {
    On,
    /// `off`: the modules go to the driver as naga reads them.
    Off,
    /// `paths`: the modules without the code of their compiled-out paths,
    /// the folded sets with the generic module, as pipeline_fold.rs made
    /// them before this pass knew their constants.
    Paths,
    /// `alt`: the folded sets with their own fragment module and with the
    /// generic one, five seconds each, to measure both in one session.
    Alternate,
    /// `alt:all`: everything and nothing, a stretch each. The scene's
    /// modules go to the driver as naga reads them and the generic
    /// pipelines made from them draw one stretch, as before this pass and
    /// pipeline_fold.rs; the folded sets draw the other, their fragment
    /// stages from their own module (their vertex stages are the generic
    /// pipelines', as ever: same positions, same depths).
    AlternateAll,
}

impl Mode {
    fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("off") => Self::Off,
            Some("paths") => Self::Paths,
            Some("alt") => Self::Alternate,
            Some("alt:all") => Self::AlternateAll,
            _ => Self::On,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Self::parse(std::env::var("AURORA_SHADER_PRUNE").ok().as_deref()))
    }

    /// Whether a folded set is made with its own fragment module, on the
    /// half of an alternation `even` says.
    pub(crate) fn sets(self, even: bool) -> bool {
        match self {
            Self::On | Self::AlternateAll => true,
            Self::Off | Self::Paths => false,
            Self::Alternate => !even,
        }
    }

    /// Whether the folded sets may draw at all, on the half of an
    /// alternation `even` says: `alt:all` keeps one half for the generic
    /// pipelines.
    pub(crate) fn folds(self, even: bool) -> bool {
        self != Self::AlternateAll || !even
    }
}

fn valid(module: &naga::Module) -> Result<(), Box<naga::WithSpan<naga::valid::ValidationError>>> {
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(module)
        .map(|_| ())
        .map_err(Box::new)
}

/// The module of `wgsl` read, valid and pruned (whether anything was), or
/// nothing where the plain source is to be used: the pruning is off, the
/// source is not a valid shader (the device says why when it is given it),
/// or the pruned module is not valid (a fault of [`prune`], logged).
fn read(label: &str, wgsl: &str) -> Option<(naga::Module, bool)> {
    if Mode::from_env() == Mode::Off {
        return None;
    }
    let started = std::time::Instant::now();
    let mut module = naga::front::wgsl::parse_str(wgsl).ok()?;
    valid(&module).ok()?;
    let stats = prune(&mut module);
    if !stats.any() {
        return Some((module, false));
    }
    if let Err(error) = valid(&module) {
        log::warn!("shader prune: the pruned `{label}` module is not valid, the plain one is used: {error:?}");
        return None;
    }
    log::info!(
        "shader prune: {label}: {} branches, {} calls, {} values, {} unreachable statements removed in {:.0} ms",
        stats.branches,
        stats.calls,
        stats.values,
        stats.unreachable,
        started.elapsed().as_secs_f64() * 1000.0
    );
    Some((module, true))
}

/// The shader module of `wgsl`, without the code its constants make dead
/// (the module's documentation), and what was read of it, for the modules
/// of its folded sets ([`folded_module`]). Draws what the plain source
/// draws.
pub fn create_shader_module_read(
    device: &wgpu::Device,
    label: &str,
    wgsl: &str,
) -> (wgpu::ShaderModule, Option<std::sync::Arc<naga::Module>>) {
    let read = read(label, wgsl);
    let source = match &read {
        // (`alt:all`: the generic pipelines as before this pass)
        Some((module, true)) if Mode::from_env() != Mode::AlternateAll => wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module.clone())),
        _ => wgpu::ShaderSource::Wgsl(wgsl.into()),
    };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source,
    });
    (module, read.map(|(module, _)| std::sync::Arc::new(module)))
}

/// Optional parts of the embedded scene that an older reload can lack.
/// The parsed shader distinguishes declarations from comments and ignores
/// WGSL whitespace. With pruning off, only parse again for external sources.
pub(crate) struct SceneEntries(Option<std::sync::Arc<naga::Module>>);

impl SceneEntries {
    pub(crate) fn new(src: &str, read: Option<&std::sync::Arc<naga::Module>>) -> Self {
        Self(read.cloned().or_else(|| {
            if crate::shader_reload::active() || std::env::var("AURORA_DEMO_WATER_SHADERS").as_deref() == Ok("1") {
                naga::front::wgsl::parse_str(src).ok().map(std::sync::Arc::new)
            } else {
                None
            }
        }))
    }

    /// Check only entry points known to exist in the embedded scene.
    pub(crate) fn has_entry(&self, stage: naga::ShaderStage, name: &str) -> bool {
        self.0
            .as_ref()
            .is_none_or(|m| m.entry_points.iter().any(|e| e.stage == stage && e.name == name))
    }

    /// Check only named overrides known to exist in the embedded scene.
    pub(crate) fn has_override(&self, name: &str) -> bool {
        self.0
            .as_ref()
            .is_none_or(|m| m.overrides.iter().any(|(_, o)| o.id.is_none() && o.name.as_deref() == Some(name)))
    }
}

/// [`create_shader_module_read`], for a module that has no folded sets.
pub fn create_shader_module(device: &wgpu::Device, label: &str, wgsl: &str) -> wgpu::ShaderModule {
    // (`alt:all`: as before this pass, in both halves)
    if Mode::from_env() == Mode::AlternateAll {
        return device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
    }
    create_shader_module_read(device, label, wgsl).0
}

/// The module `read` of a scene source, for the fragment stages of the
/// pipelines that set the constants `given`: without the code those values
/// make dead. None when they make none dead, or when the module pruned is
/// not valid (logged): the generic module then serves.
pub fn folded_module(device: &wgpu::Device, label: &str, read: &naga::Module, given: &[(&str, f64)]) -> Option<wgpu::ShaderModule> {
    let started = std::time::Instant::now();
    let mut module = read.clone();
    let stats = prune_given(&mut module, given);
    if !stats.any() {
        return None;
    }
    if let Err(error) = valid(&module) {
        log::warn!("shader prune: the `{label}` module pruned for its pipeline constants is not valid, the generic one is used: {error:?}");
        return None;
    }
    log::info!(
        "shader prune: {label}: {} branches, {} calls, {} values, {} unreachable statements removed in {:.0} ms",
        stats.branches,
        stats.calls,
        stats.values,
        stats.unreachable,
        started.elapsed().as_secs_f64() * 1000.0
    );
    Some(device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
    }))
}

/// One entry point as a backend gets it for a pipeline that sets
/// `constants` (naga's own preparation, then SPIR-V): its functions and its
/// size in words.
#[cfg(test)]
pub(crate) fn staged(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    stage: naga::ShaderStage,
    entry: &str,
    constants: &[(&str, f64)],
) -> (usize, usize) {
    let constants = constants.iter().map(|(name, value)| (name.to_string(), *value)).collect();
    let (module, info) = naga::back::pipeline_constants::process_overrides(module, info, Some((stage, entry)), &constants)
        .unwrap_or_else(|e| panic!("{entry}: {e}"));
    let options = naga::back::spv::Options {
        lang_version: (1, 5),
        ..Default::default()
    };
    let pipeline = naga::back::spv::PipelineOptions {
        shader_stage: stage,
        entry_point: entry.into(),
    };
    let words = naga::back::spv::write_vec(&module, &info, &options, Some(&pipeline))
        .unwrap_or_else(|e| panic!("{entry}: {e}"))
        .len();
    (module.functions.len(), words)
}

/// The names of the functions and of the global variables one entry point keeps
/// as a backend gets it for a pipeline that sets `constants` (naga's own
/// preparation).
#[cfg(test)]
pub(crate) fn kept_of(
    module: &naga::Module,
    stage: naga::ShaderStage,
    entry: &str,
    constants: &[(&str, f64)],
) -> (Vec<String>, Vec<String>) {
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(module)
        .unwrap_or_else(|e| panic!("the module is not valid: {e:?}"));
    let constants = constants.iter().map(|(name, value)| (name.to_string(), *value)).collect();
    let (module, _) = naga::back::pipeline_constants::process_overrides(module, &info, Some((stage, entry)), &constants)
        .unwrap_or_else(|e| panic!("{entry}: {e}"));
    (
        module.functions.iter().filter_map(|(_, f)| f.name.clone()).collect(),
        module.global_variables.iter().filter_map(|(_, v)| v.name.clone()).collect(),
    )
}

/// The functions alone of [`kept_of`].
#[cfg(test)]
pub(crate) fn functions_of(module: &naga::Module, stage: naga::ShaderStage, entry: &str, constants: &[(&str, f64)]) -> Vec<String> {
    kept_of(module, stage, entry, constants).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(source: &str) -> naga::Module {
        naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)))
    }

    fn validated(module: &naga::Module) -> naga::valid::ModuleInfo {
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(module)
            .unwrap_or_else(|e| panic!("the module is not valid: {e:?}"))
    }

    /// The module of `source` pruned, checked valid before and after, then
    /// compacted as naga does for a pipeline: what a driver is given.
    fn pruned(source: &str) -> (naga::Module, Stats) {
        let mut module = parsed(source);
        validated(&module);
        let stats = prune(&mut module);
        validated(&module);
        naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
        validated(&module);
        (module, stats)
    }

    fn statements(block: &Block, count: &mut dyn FnMut(&Statement)) {
        for statement in block.iter() {
            count(statement);
            match statement {
                Statement::Block(inner) => statements(inner, count),
                Statement::If { accept, reject, .. } => {
                    statements(accept, count);
                    statements(reject, count);
                }
                Statement::Switch { cases, .. } => cases.iter().for_each(|case| statements(&case.body, count)),
                Statement::Loop { body, continuing, .. } => {
                    statements(body, count);
                    statements(continuing, count);
                }
                _ => {}
            }
        }
    }

    /// How many statements of the whole module `what` holds for.
    fn count(module: &naga::Module, what: impl Fn(&Statement) -> bool) -> usize {
        let mut n = 0;
        let bodies = module
            .functions
            .iter()
            .map(|(_, f)| &f.body)
            .chain(module.entry_points.iter().map(|e| &e.function.body));
        for body in bodies {
            statements(body, &mut |s| n += usize::from(what(s)));
        }
        n
    }

    fn ifs(module: &naga::Module) -> usize {
        count(module, |s| matches!(s, Statement::If { .. }))
    }

    fn calls(module: &naga::Module) -> usize {
        count(module, |s| matches!(s, Statement::Call { .. }))
    }

    fn function_names(module: &naga::Module) -> Vec<&str> {
        module.functions.iter().filter_map(|(_, f)| f.name.as_deref()).collect()
    }

    fn global_names(module: &naga::Module) -> Vec<&str> {
        module.global_variables.iter().filter_map(|(_, g)| g.name.as_deref()).collect()
    }

    const HEAD: &str = "
        struct Frame { mode: vec4<u32>, misc: vec4<f32> }
        @group(0) @binding(0) var<uniform> frame: Frame;
        @group(0) @binding(1) var tex: texture_2d<f32>;
        @group(0) @binding(2) var samp: sampler;
    ";

    #[test]
    fn a_constant_condition_keeps_the_branch_taken_alone() {
        let source = format!(
            "{HEAD}
            const PATH: bool = false;
            fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(frame.misc.x);
                if (PATH) {{ colour += costly(uv); }} else {{ colour.y = 1.0; }}
                return colour;
            }}"
        );
        let (module, stats) = pruned(&source);
        assert_eq!(stats.branches, 1);
        assert_eq!(ifs(&module), 0);
        // the function only the dead branch called is gone, and with it
        // the texture and the sampler nothing reads any more
        assert!(function_names(&module).is_empty());
        assert_eq!(global_names(&module), ["frame"]);
        // with the path on, everything stays
        let (module, stats) = pruned(&source.replace("PATH: bool = false", "PATH: bool = true"));
        assert_eq!(stats.branches, 1);
        assert_eq!(function_names(&module), ["costly"]);
        assert_eq!(global_names(&module), ["frame", "tex", "samp"]);
    }

    #[test]
    fn a_condition_that_is_not_known_is_left_alone() {
        let source = format!(
            "{HEAD}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(0.0);
                if (frame.mode.x != 0u) {{ colour.x = 1.0; }}
                if (uv.x > 0.5 && frame.misc.y > 0.0) {{ colour.y = 1.0; }}
                return colour;
            }}"
        );
        let before = parsed(&source);
        let (module, stats) = pruned(&source);
        assert_eq!(stats, Stats::default());
        assert_eq!(ifs(&module), ifs(&before));
        assert_eq!(
            module.entry_points[0].function.expressions.len(),
            before.entry_points[0].function.expressions.len()
        );
    }

    /// naga writes `a && b` as a variable set in an `if`: a constant on
    /// either side must still reach the condition that reads the variable.
    #[test]
    fn the_logical_operators_are_followed_through_their_variable() {
        // (the `if`s left, `None` for one or more, and the calls left)
        for (condition, tests, called) in [
            ("OFF && frame.mode.x != 0u", Some(0), 0),
            // (the test of the left side stays, around two writes of `false`)
            ("frame.mode.x != 0u && OFF", Some(1), 0),
            ("ON || frame.mode.x != 0u", Some(0), 1),
            ("OFF || frame.mode.x != 0u", None, 1),
            ("ON && frame.mode.x != 0u", None, 1),
            ("!(ON || frame.mode.x != 0u) && frame.mode.y != 0u", Some(0), 0),
            ("(OFF && frame.mode.x != 0u) || (ON && OFF)", Some(0), 0),
            ("(BITS & 4u) != 0u && frame.mode.x != 0u", Some(0), 0),
            ("(BITS & 2u) != 0u || frame.mode.x != 0u", Some(0), 1),
        ] {
            let source = format!(
                "{HEAD}
                const ON: bool = true;
                const OFF: bool = false;
                const BITS: u32 = 3u;
                fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
                @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                    var colour = vec4<f32>(0.0);
                    if ({condition}) {{ colour = costly(uv); }}
                    return colour;
                }}"
            );
            let (module, _) = pruned(&source);
            match tests {
                Some(tests) => assert_eq!(ifs(&module), tests, "{condition}"),
                None => assert!(ifs(&module) >= 1, "{condition}"),
            }
            assert_eq!(calls(&module), called, "{condition}");
            assert_eq!(function_names(&module).is_empty(), called == 0, "{condition}");
        }
    }

    /// The shaders read their switches through functions: one that returns
    /// the same value whatever happens is that value where it is called.
    #[test]
    fn a_function_that_returns_a_known_value_is_that_value() {
        let source = format!(
            "{HEAD}
            const PATH: bool = false;
            const FOLDED: bool = true;
            fn traced() -> bool {{ return PATH && (frame.mode.z & 4u) != 0u; }}
            fn mode() -> u32 {{ if (FOLDED) {{ return 5u; }} return frame.mode.w; }}
            fn misc() -> vec4<f32> {{ if (FOLDED) {{ return vec4<f32>(0.0, 1.0, frame.misc.z, 2.0); }} return frame.misc; }}
            fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(0.0);
                if (traced()) {{ colour += costly(uv); }}
                if ((mode() & 2u) != 0u) {{ colour += costly(uv); }}
                if ((mode() & 4u) != 0u) {{ colour.x = 1.0; }}
                if (misc().x > 0.5) {{ colour += costly(uv); }}
                if (misc().y > 0.5) {{ colour.y = 1.0; }}
                let m = misc();
                if (m.w < 1.0 || m.x != 0.0) {{ colour += costly(uv); }}
                if (m.z > 0.5) {{ colour.z = 1.0; }}
                return colour;
            }}"
        );
        let (module, stats) = pruned(&source);
        // only the component read from the uniform is still tested
        assert_eq!(ifs(&module), 1);
        assert!(stats.calls >= 3, "{stats:?}");
        // nothing samples the texture any more; the vector's function stays
        // for its third component
        assert_eq!(function_names(&module), ["misc"]);
        assert_eq!(global_names(&module), ["frame"]);
    }

    #[test]
    fn a_function_with_an_effect_or_two_ways_out_is_still_called() {
        let source = format!(
            "{HEAD}
            var<private> counter: u32;
            fn counted() -> bool {{ counter += 1u; return false; }}
            fn either(uv: vec2<f32>) -> bool {{ if (uv.x > 0.5) {{ return false; }} return false; }}
            fn discards(uv: vec2<f32>) -> bool {{ if (uv.y > 0.5) {{ discard; }} return false; }}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(f32(counter));
                if (counted()) {{ colour.x = 1.0; }}
                if (either(uv)) {{ colour.y = 1.0; }}
                if (discards(uv)) {{ colour.z = 1.0; }}
                return colour;
            }}"
        );
        let (module, _) = pruned(&source);
        assert_eq!(calls(&module), 3);
        assert_eq!(function_names(&module), ["counted", "either", "discards"]);
        // the one that counts returns a known value all the same: its test
        // goes, its call stays
        assert_eq!(count(&module, |s| matches!(s, Statement::Store { .. })), 3);
    }

    #[test]
    fn a_variable_is_known_only_where_it_cannot_have_changed() {
        let body = |lines: &str| {
            format!(
                "{HEAD}
                fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
                fn writes(p: ptr<function, bool>) {{ *p = true; }}
                @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                    var colour = vec4<f32>(0.0);
                    {lines}
                    if (flag) {{ colour = costly(uv); }}
                    return colour;
                }}"
            )
        };
        for (lines, dead) in [
            // declared off and never written
            ("var flag = false;", true),
            // written off on every way
            ("var flag = true; if (uv.x > 0.5) { flag = false; } else { flag = false; }", true),
            // written on one way only
            ("var flag = false; if (uv.x > 0.5) { flag = true; }", false),
            // written in a loop
            ("var flag = false; for (var i = 0; i < 2; i++) { flag = uv.x > 0.5; }", false),
            // written in a switch
            (
                "var flag = false; switch (u32(uv.x)) { case 1u { flag = true; } default {} }",
                false,
            ),
            // handed to a function that writes it
            ("var flag = false; writes(&flag);", false),
            // written through a uniform
            ("var flag = false; flag = frame.mode.x != 0u;", false),
            // no value given: nothing is assumed of it
            ("var flag: bool;", false),
        ] {
            let (module, _) = pruned(&body(lines));
            let costly = function_names(&module).contains(&"costly");
            assert_eq!(!costly, dead, "{lines}");
        }
    }

    #[test]
    fn what_follows_a_return_is_dropped() {
        let source = format!(
            "{HEAD}
            const EARLY: bool = true;
            fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                if (EARLY) {{ return vec4<f32>(frame.misc.x); }}
                return costly(uv);
            }}"
        );
        let (module, stats) = pruned(&source);
        assert!(stats.unreachable >= 1);
        assert!(function_names(&module).is_empty());
        assert_eq!(count(&module, |s| matches!(s, Statement::Return { .. })), 1);
    }

    #[test]
    fn only_exact_results_are_computed_here() {
        let l = |v: u32| Literal::U32(v);
        assert_eq!(binary(BinaryOperator::And, l(6), l(3)), Some(l(2)));
        assert_eq!(binary(BinaryOperator::Add, l(u32::MAX), l(2)), Some(l(1)));
        assert_eq!(binary(BinaryOperator::ShiftLeft, l(1), l(31)), Some(l(1 << 31)));
        assert_eq!(binary(BinaryOperator::ShiftLeft, l(1), l(32)), None);
        assert_eq!(binary(BinaryOperator::Divide, l(4), l(2)), None);
        assert_eq!(binary(BinaryOperator::Modulo, l(4), l(0)), None);
        assert_eq!(binary(BinaryOperator::NotEqual, l(4), l(0)), Some(Literal::Bool(true)));
        // floats: compared, never added
        let f = Literal::F32;
        assert_eq!(binary(BinaryOperator::Greater, f(0.75), f(0.5)), Some(Literal::Bool(true)));
        assert_eq!(binary(BinaryOperator::Equal, f(f32::NAN), f(f32::NAN)), Some(Literal::Bool(false)));
        assert_eq!(binary(BinaryOperator::Add, f(0.1), f(0.2)), None);
        assert_eq!(binary(BinaryOperator::Multiply, f(2.0), f(2.0)), None);
        // mixed kinds are never folded
        assert_eq!(binary(BinaryOperator::Equal, l(1), Literal::I32(1)), None);
        assert_eq!(unary(UnaryOperator::LogicalNot, Literal::Bool(false)), Some(Literal::Bool(true)));
        assert_eq!(unary(UnaryOperator::LogicalNot, l(0)), None);
        assert_eq!(unary(UnaryOperator::Negate, Literal::I32(i32::MIN)), Some(Literal::I32(i32::MIN)));
        // conversions: exact ones only
        use naga::ScalarKind as K;
        assert_eq!(converted(l(3), K::Float, 4), Some(f(3.0)));
        assert_eq!(converted(l((1 << 24) + 1), K::Float, 4), None);
        assert_eq!(converted(f(3.0), K::Uint, 4), None);
        assert_eq!(converted(Literal::Bool(true), K::Uint, 4), Some(l(1)));
        assert_eq!(converted(l(3), K::Float, 8), None);
    }

    /// A value named in the code removed would stay in the module with what
    /// it reads, and naga's compaction stops on a call's result that has no
    /// call left.
    #[test]
    fn a_name_in_the_code_removed_does_not_keep_it() {
        let source = format!(
            "{HEAD}
            const PATH: bool = false;
            fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(frame.misc.x);
                if (PATH) {{
                    let shade = costly(uv);
                    let texel = textureSampleLevel(tex, samp, uv, 1.0);
                    colour += shade * texel;
                }}
                let kept = colour * 2.0;
                return kept;
            }}"
        );
        let (module, stats) = pruned(&source);
        assert_eq!(stats.branches, 1);
        assert!(function_names(&module).is_empty());
        assert_eq!(global_names(&module), ["frame"]);
        let names = module.entry_points[0].function.named_expressions.values().collect::<Vec<_>>();
        assert_eq!(names, ["uv", "kept"]);
    }

    /// A pipeline that sets a constant is refused by naga when the module
    /// has no such constant: the ones only the code removed read stay.
    #[test]
    fn a_pipeline_constant_only_the_code_removed_reads_stays() {
        let source = format!(
            "{HEAD}
            const PATH: bool = false;
            override ONLY_THERE: bool = false;
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(frame.misc.x);
                if (PATH) {{ if (ONLY_THERE) {{ colour.y = uv.x; }} }}
                return colour;
            }}"
        );
        let mut module = parsed(&source);
        validated(&module);
        assert_eq!(prune(&mut module).branches, 1);
        let info = validated(&module);
        assert_eq!(module.overrides.len(), 1);
        let constants = [("ONLY_THERE".to_string(), 1.0)].into_iter().collect();
        let staged =
            naga::back::pipeline_constants::process_overrides(&module, &info, Some((naga::ShaderStage::Fragment, "fs")), &constants);
        assert!(staged.is_ok(), "{:?}", staged.err());
    }

    /// The shaders' switches begin with `if (!PATH) { return false; }`: with
    /// the path out, that is the whole function, and its callers know it.
    #[test]
    fn an_early_return_taken_for_sure_is_the_whole_function() {
        let source = format!(
            "{HEAD}
            const PATH: bool = false;
            fn on() -> bool {{
                if (!PATH) {{ return false; }}
                return frame.mode.x != 0u;
            }}
            fn costly(uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(tex, samp, uv, 0.0); }}
            @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
                var colour = vec4<f32>(frame.misc.x);
                if (on()) {{ colour += costly(uv); }}
                return colour;
            }}"
        );
        let (module, stats) = pruned(&source);
        assert_eq!((stats.branches, stats.calls), (2, 1), "{stats:?}");
        assert!(function_names(&module).is_empty());
        assert_eq!((ifs(&module), calls(&module)), (0, 0));
        // with the path in, the switch is read from the frame as before
        let (module, _) = pruned(&source.replace("PATH: bool = false", "PATH: bool = true"));
        assert_eq!(function_names(&module), ["on", "costly"]);
        assert_eq!((ifs(&module), calls(&module)), (1, 2));
    }

    #[test]
    fn the_mode_reads_off_the_paths_alone_and_the_alternation() {
        assert_eq!(Mode::parse(None), Mode::On);
        assert_eq!(Mode::parse(Some("1")), Mode::On);
        assert_eq!(Mode::parse(Some(" off ")), Mode::Off);
        assert_eq!(Mode::parse(Some("paths")), Mode::Paths);
        assert_eq!(Mode::parse(Some("alt")), Mode::Alternate);
        assert_eq!(Mode::parse(Some("alt:all")), Mode::AlternateAll);
        // everything and nothing: the sets draw one half, with their module
        assert!(Mode::AlternateAll.sets(true) && Mode::AlternateAll.sets(false));
        assert!(!Mode::AlternateAll.folds(true) && Mode::AlternateAll.folds(false));
        assert!(
            [Mode::On, Mode::Off, Mode::Paths, Mode::Alternate]
                .iter()
                .all(|m| m.folds(true) && m.folds(false))
        );
        // a folded set has its own fragment module...
        assert!(Mode::On.sets(true) && Mode::On.sets(false));
        assert!(!Mode::Off.sets(true) && !Mode::Off.sets(false));
        assert!(!Mode::Paths.sets(true) && !Mode::Paths.sets(false));
        // ...on one half of an alternation
        assert!(!Mode::Alternate.sets(true) && Mode::Alternate.sets(false));
    }

    /// The number of a pipeline constant is read as naga reads it for the
    /// pipeline, or not at all.
    #[test]
    fn a_given_number_is_the_one_naga_gives_the_shader() {
        use naga::Scalar as S;
        assert_eq!(given_literal(1.0, S::BOOL), Some(Literal::Bool(true)));
        assert_eq!(given_literal(-2.5, S::BOOL), Some(Literal::Bool(true)));
        assert_eq!(given_literal(0.0, S::BOOL), Some(Literal::Bool(false)));
        assert_eq!(given_literal(f64::NAN, S::BOOL), Some(Literal::Bool(false)));
        assert_eq!(given_literal(3.9, S::U32), Some(Literal::U32(3)));
        assert_eq!(given_literal(f64::from(0x8100_8402_u32), S::U32), Some(Literal::U32(0x8100_8402)));
        assert_eq!(given_literal(-1.0, S::U32), None);
        assert_eq!(given_literal(4_294_967_296.0, S::U32), None);
        assert_eq!(given_literal(f64::INFINITY, S::U32), None);
        assert_eq!(given_literal(-3.9, S::I32), Some(Literal::I32(-3)));
        assert_eq!(given_literal(2_147_483_648.0, S::I32), None);
        assert_eq!(given_literal(f64::from(-0.5_f32), S::F32), Some(Literal::F32(-0.5)));
        assert_eq!(given_literal(1e300, S::F32), None);
        assert_eq!(given_literal(f64::NAN, S::F32), None);
        assert_eq!(given_literal(1.0, S::F64), None);
    }

    const FOLDED: &str = "
        override FOLD: bool = false;
        override FOLD_X: f32 = 0.0;
        override FOLD_BITS: u32 = 0u;
        override OTHER: bool = false;
        fn misc() -> vec4<f32> {
            if (FOLD) { return vec4<f32>(FOLD_X, frame.misc.y, 0.0, 0.0); }
            return frame.misc;
        }
        fn costly(uv: vec2<f32>) -> vec4<f32> { return textureSampleLevel(tex, samp, uv, 0.0); }
        @vertex fn vs(@builtin(vertex_index) n: u32) -> @builtin(position) vec4<f32> {
            return vec4<f32>(misc().x, f32(n), 0.0, 1.0);
        }
        @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
            var colour = vec4<f32>(misc().y);
            if (misc().x > 0.5) { colour += costly(uv); }
            if ((FOLD_BITS & 4u) != 0u) { colour.x = 1.0; }
            if (OTHER) { colour.y = 1.0; }
            return colour;
        }";

    /// The frame's switches (pipeline_fold.rs) are pipeline constants: with
    /// their values given, the code they turn off goes like a constant's,
    /// and the pipeline still sets every one of them.
    #[test]
    fn the_pipeline_constants_given_are_followed_and_stay() {
        let source = format!("{HEAD}{FOLDED}");
        let plain = parsed(&source);
        let plain_info = validated(&plain);
        // nothing is known of a pipeline constant that is not given
        let mut module = plain.clone();
        assert!(!prune(&mut module).any());
        let given = [("FOLD", 1.0), ("FOLD_X", 0.0), ("FOLD_BITS", 3.0)];
        let stats = prune_given(&mut module, &given);
        // the accessor's own test, the one on what it returns, the bits'
        assert_eq!(stats.branches, 3, "{stats:?}");
        let info = validated(&module);
        assert_eq!(module.overrides.len(), plain.overrides.len());
        assert_eq!(ifs(&module), 1, "the constant that is not given is still read");
        // the fragment stage as its pipeline gets it: the texture read is
        // gone with its function, and less is translated
        let was = staged(&plain, &plain_info, naga::ShaderStage::Fragment, "fs", &given);
        let now = staged(&module, &info, naga::ShaderStage::Fragment, "fs", &given);
        assert_eq!((was.0, now.0), (2, 1));
        assert!(now.1 < was.1, "{was:?} -> {now:?}");
        // and every constant can be set as before, one not given included
        let all = [("FOLD", 1.0), ("FOLD_X", 0.0), ("FOLD_BITS", 3.0), ("OTHER", 1.0)];
        staged(&module, &info, naga::ShaderStage::Fragment, "fs", &all);
    }

    /// Other values, other code: a module made for a set's constants is for
    /// the stages that set them, each value as the pipeline would read it.
    #[test]
    fn the_values_given_choose_the_code_kept() {
        let source = format!("{HEAD}{FOLDED}");
        let kept = |given: &[(&str, f64)]| {
            let mut module = parsed(&source);
            let stats = prune_given(&mut module, given);
            let info = validated(&module);
            let (functions, _) = staged(&module, &info, naga::ShaderStage::Fragment, "fs", given);
            (stats.branches, ifs(&module), functions)
        };
        // the switch read as on: the texture read stays, without its test
        assert_eq!(kept(&[("FOLD", 1.0), ("FOLD_X", 1.0), ("FOLD_BITS", 3.0)]), (3, 1, 2));
        // the bit set: its write stays, without its test
        assert_eq!(kept(&[("FOLD", 1.0), ("FOLD_X", 0.0), ("FOLD_BITS", 4.0)]), (3, 1, 1));
        // not folded: the uniform is read, and only the accessor's test goes
        assert_eq!(kept(&[("FOLD", 0.0), ("FOLD_X", 1.0)]), (1, 3, 2));
        // a number naga refuses the pipeline for is not followed
        let mut module = parsed(&source);
        let refused = [("FOLD", 1.0), ("FOLD_X", 0.0), ("FOLD_BITS", -1.0)];
        assert_eq!(prune_given(&mut module, &refused).branches, 2);
        validated(&module);
        // a constant that is not the module's changes nothing
        let mut module = parsed(&source);
        assert!(!prune_given(&mut module, &[("ELSEWHERE", 1.0)]).any());
        assert_eq!(ifs(&module), 4);
    }

    #[test]
    fn reloaded_entries_ignore_spacing_and_commented_out_declarations() {
        let source = r#"
            // @vertex fn vs_rain_far(
            // override RAIN_BUILD_UNORM: bool = false;
            override RAIN_ONLY : bool = false;
            @vertex fn vs_rain_wet () -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
            @fragment fn fs_rain_rings () -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
        "#;
        let module = std::sync::Arc::new(parsed(source));
        let entries = SceneEntries::new(source, Some(&module));
        assert_eq!(crate::renderer::rain_far_vertex(&entries), "vs_rain_wet");
        assert!(entries.has_entry(naga::ShaderStage::Fragment, "fs_rain_rings"));
        assert!(!entries.has_entry(naga::ShaderStage::Vertex, "fs_rain_rings"));
        assert!(entries.has_override("RAIN_ONLY") && !entries.has_override("RAIN_BUILD_UNORM"));
    }

    /// The scene's own module: every entry point is still translated once
    /// pruned, whatever the optional paths, and a path compiled out is code
    /// the drivers are no longer given.
    #[test]
    fn the_scene_module_is_pruned_of_its_compiled_out_paths() {
        use crate::shader_paths::ShaderPaths;
        let mut results = Vec::new();
        for (name, paths) in [("all paths", ShaderPaths::ALL), ("no path", ShaderPaths::NONE)] {
            let source = crate::renderer::scene_shader_source(wgpu::Features::empty(), paths);
            let plain = std::sync::Arc::new(parsed(&source));
            let plain_info = validated(&plain);
            let mut module = (*plain).clone();
            let started = std::time::Instant::now();
            let stats = prune(&mut module);
            let took = started.elapsed();
            let info = validated(&module);
            assert_eq!(module.overrides.len(), plain.overrides.len());
            assert_eq!(module.entry_points.len(), plain.entry_points.len());
            // The distant rain shares its vertex output type with its
            // fragment input. A module can validate with an incompatible pair.
            let stage = |name: &str| &module.entry_points.iter().find(|e| e.name == name).unwrap().function;
            let entries = SceneEntries::new(&source, Some(&plain));
            let vs = stage(crate::renderer::rain_far_vertex(&entries));
            assert_eq!(vs.result.as_ref().unwrap().ty, stage("fs_rain_far").arguments[0].ty);
            let (mut was_total, mut now_total) = ((0, 0), (0, 0));
            for entry in &plain.entry_points {
                let was = staged(&plain, &plain_info, entry.stage, &entry.name, &[]);
                let now = staged(&module, &info, entry.stage, &entry.name, &[]);
                assert!(now.0 <= was.0, "{}: functions {} -> {}", entry.name, was.0, now.0);
                was_total = (was_total.0 + was.0, was_total.1 + was.1);
                now_total = (now_total.0 + now.0, now_total.1 + now.1);
            }
            eprintln!(
                "scene, {name}: {stats:?} in {took:?}; {} entry points, functions {} -> {}, words {} -> {}",
                plain.entry_points.len(),
                was_total.0,
                now_total.0,
                was_total.1,
                now_total.1
            );
            assert!(now_total.1 <= was_total.1, "{name}: {} -> {} words", was_total.1, now_total.1);
            results.push((stats, was_total, now_total));
        }
        // a path compiled out is code removed: more of it than with every
        // path in, functions with it
        let (all, none) = (&results[0], &results[1]);
        assert!(none.0.branches > all.0.branches, "{none:?} / {all:?}");
        assert!(none.2.0 < none.1.0, "{none:?}");
        assert!(none.2.1 < none.1.1, "{none:?}");
    }

    /// How many times the code of `target` is in `function` once every call
    /// is inlined, as the drivers' compilers have it.
    fn copies(
        module: &naga::Module,
        function: &naga::Function,
        target: naga::Handle<Function>,
        known: &mut std::collections::HashMap<naga::Handle<Function>, u64>,
    ) -> u64 {
        let mut called = Vec::new();
        statements(&function.body, &mut |statement| {
            if let Statement::Call { function, .. } = statement {
                called.push(*function);
            }
        });
        let mut total = 0;
        for callee in called {
            total += if callee == target {
                1
            } else if let Some(&n) = known.get(&callee) {
                n
            } else {
                let n = copies(module, &module.functions[callee], target, known);
                known.insert(callee, n);
                n
            };
        }
        total
    }

    /// The functions that call `target` themselves, among `function` (named
    /// `name`) and what it calls; `seen` holds the ones already looked at.
    fn callers(
        module: &naga::Module,
        name: &str,
        function: &naga::Function,
        target: naga::Handle<Function>,
        seen: &mut std::collections::HashSet<naga::Handle<Function>>,
        found: &mut std::collections::BTreeSet<String>,
    ) {
        let mut called = Vec::new();
        statements(&function.body, &mut |statement| {
            if let Statement::Call { function, .. } = statement {
                called.push(*function);
            }
        });
        for callee in called {
            if callee == target {
                found.insert(name.to_owned());
            } else if seen.insert(callee) {
                let inner = &module.functions[callee];
                callers(module, inner.name.as_deref().unwrap_or("unnamed"), inner, target, seen, found);
            }
        }
    }

    /// The scene's module in Metal's language, for its fragment `entry`, with
    /// the pipeline's `constants`.
    fn on_metal(entry: &str, constants: &[(&str, f64)]) -> String {
        use naga::back::msl;
        let module = parsed(&crate::renderer::scene_shader_source(
            wgpu::Features::empty(),
            crate::shader_paths::ShaderPaths::ALL,
        ));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("the scene's module is valid");
        let entry = module.entry_points.iter().find(|e| e.name == entry).expect("the entry point");
        let options = msl::Options {
            lang_version: (3, 0),
            fake_missing_bindings: true,
            ..Default::default()
        };
        let pipeline = msl::PipelineOptions {
            entry_point: Some((entry.stage, entry.name.clone())),
            ..Default::default()
        };
        let constants = constants.iter().map(|(name, value)| ((*name).to_owned(), *value)).collect();
        let (module, info) =
            naga::back::pipeline_constants::process_overrides(&module, &info, None, &constants).expect("the pipeline's constants");
        msl::write_string(&module, &info, &options, &pipeline).expect("Metal's shader").0
    }

    #[test]
    fn exact_blend_reads_the_precomputed_atmosphere_on_metal() {
        let text = on_metal("fs_blend_once", &[("WATER_CLIP", 1.0)]);
        assert!(text.contains(".sky_air"));
    }

    /// The waves' test stays a function of its own on Metal, called and not
    /// copied into each fragment that takes fog: Apple's compiler crashed
    /// (XPC_ERROR_CONNECTION_INTERRUPTED) on some of those fragments with
    /// the waves' code in them, and the ones it took drew slower. naga
    /// writes a function whose name ends in `_noinline` so, in our fork.
    #[test]
    fn the_waves_test_is_never_inlined_on_metal() {
        let text = on_metal("fs_opaque", &[]);
        assert!(text.contains("__attribute__((noinline)) bool water_fx_under_waves_noinline("));
    }

    /// The probes' irradiance capture fogs a face twice, its colour and the
    /// sky's part of it: the second time by a call. With the fog's code
    /// copied in again, Apple's compiler did not make the terrain's pipeline
    /// ("Internal compiler error" on an M4), and each frame that drew the
    /// capture was lost.
    #[test]
    fn the_irradiance_captures_second_fog_is_never_inlined_on_metal() {
        for entry in ["fs_terrain", "fs_terrain_pbr", "fs_reflect"] {
            let text = on_metal(entry, &[("CAPTURE_SKY_ALPHA", 1.0)]);
            assert!(
                text.contains("__attribute__((noinline)) metal::float3 capture_fog_noinline("),
                "`{entry}`: the second fog is not a call"
            );
            // its definition, and the one call of `capture_sky_through`
            assert_eq!(text.matches("capture_fog_noinline(").count(), 2, "`{entry}`");
        }
    }

    /// The wind's waves (`water_fx_wave`, some 1,900 lines once inlined) are
    /// worked out where a fragment asks whether the water fogs it
    /// (`water_fogs_source`). The test is asked once for a point and the wave
    /// called from one place: each further call is the waves' code again in
    /// the compiled shader. With four copies in a shaded fragment and in an
    /// impostor's card (six in the terrain and in a particle), an Apple
    /// GPU's compiler gave up on the cards.
    #[test]
    fn the_waves_code_is_in_a_fogged_fragment_once() {
        let source = crate::renderer::scene_shader_source(wgpu::Features::empty(), crate::shader_paths::ShaderPaths::ALL);
        let module = parsed(&source);
        let named = |name: &str| {
            module
                .functions
                .iter()
                .find(|(_, f)| f.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no `{name}` in the scene's module"))
        };
        let (wave, _) = named("water_fx_wave");
        let mut known = std::collections::HashMap::new();
        for name in [
            "water_fx_under_waves_noinline",
            "water_fogs_source",
            "apply_fog",
            "shade_material",
            "impostor_color",
            "terrain_color",
            "terrain_pbr_shaded",
            "water_particle_color",
            "snow_cover",
        ] {
            let n = copies(&module, named(name).1, wave, &mut known);
            assert_eq!(n, 1, "`{name}` holds the waves' code {n} times");
        }
        // and so the fragments they shade: an opaque face, an impostor's
        // card, the terrain, a particle, the sea's spray (above and under
        // the surface) and the rain's wet ground with its snow
        for name in [
            "fs_opaque",
            "fs_mask",
            "fs_impostor",
            "fs_terrain",
            "fs_terrain_pbr",
            "fs_particle",
            "fs_water_particle",
            "fs_water_particle_under",
            "fs_rain_wet",
            "fs_rain_wet_g",
        ] {
            let entry = module
                .entry_points
                .iter()
                .find(|e| e.name == name)
                .unwrap_or_else(|| panic!("no `{name}` in the scene's module"));
            let n = copies(&module, &entry.function, wave, &mut known);
            assert_eq!(n, 1, "`{name}` holds the waves' code {n} times");
        }
        // and the wave is called by its test alone, which Metal keeps a
        // call (`the_waves_test_is_never_inlined_on_metal`): a fragment that
        // called the wave itself would have its code inlined again, the
        // one Apple's compiler crashed on. (The water's own vertex shader
        // calls it too, `vs_water` in env.wgsl: not a fragment.)
        let (mut seen, mut found) = Default::default();
        for entry in module.entry_points.iter().filter(|e| e.stage == naga::ShaderStage::Fragment) {
            callers(&module, &entry.name, &entry.function, wave, &mut seen, &mut found);
        }
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["water_fx_under_waves_noinline"],
            "what calls the wave in the scene's fragments"
        );
    }

    /// The drivers inline every call, so a heavy function written twice is
    /// compiled twice: these are each called from one place.
    #[test]
    fn the_scene_shaders_heavy_code_is_called_from_one_place() {
        let source = crate::renderer::scene_shader_source(wgpu::Features::empty(), crate::shader_paths::ShaderPaths::ALL);
        let module = parsed(&source);
        let named = |name: &str| {
            module
                .functions
                .iter()
                .find(|(_, f)| f.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no `{name}` in the scene's module"))
        };
        for (caller, callee) in [
            ("shade_material", "sun_shadow"),
            ("shade_material", "legacy_light"),
            ("avatar_wet_on", "sun_shadow"),
            ("avatar_wet_on", "avatar_wet_env"),
            ("sun_shadow", "shadow_factor"),
            ("shadow_factor", "cascade_shadow"),
            ("apply_fog_known", "weather_fog"),
            ("weather_fog", "fog_segment"),
            ("terrain_color", "weather_fog"),
            ("terrain_pbr_shaded", "weather_fog"),
            ("impostor_color", "weather_fog"),
        ] {
            let n = copies(&module, named(caller).1, named(callee).0, &mut std::collections::HashMap::new());
            assert_eq!(n, 1, "`{caller}` holds `{callee}` {n} times");
        }
        // the far terrain is a module of its own
        let far = crate::far_terrain::shader_source(wgpu::Features::empty(), crate::shader_paths::ShaderPaths::ALL);
        let far = parsed(&far);
        let named = |name: &str| {
            far.functions
                .iter()
                .find(|(_, f)| f.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no `{name}` in the far terrain's module"))
        };
        let n = copies(
            &far,
            named("far_lit").1,
            named("weather_fog").0,
            &mut std::collections::HashMap::new(),
        );
        assert_eq!(n, 1, "`far_lit` holds `weather_fog` {n} times");
    }

    /// Each set of paths the settings can ask for, in the scene's module
    /// and in the screen-space reflections': valid once pruned, and every
    /// entry point translated.
    #[test]
    fn every_set_of_paths_is_still_translated_once_pruned() {
        use crate::shader_paths::ShaderPaths;
        for bits in 0..8u32 {
            // (the settings' three paths as the bits say, the frames' all in)
            let paths = ShaderPaths::ALL
                .without(ShaderPaths::SOFT)
                .without(ShaderPaths::TRACED)
                .without(ShaderPaths::SHADOW)
                .with(ShaderPaths::SOFT, bits & 1 != 0)
                .with(ShaderPaths::TRACED, bits & 2 != 0)
                .with(ShaderPaths::SHADOW, bits & 4 != 0);
            let reflections = format!(
                "{}\n{}",
                crate::renderer::common_shader_for(paths),
                include_str!("shaders/ssr.wgsl")
            );
            let scene = crate::renderer::scene_shader_source(wgpu::Features::empty(), paths);
            for source in [scene, reflections] {
                let mut module = parsed(&source);
                validated(&module);
                prune(&mut module);
                let info = validated(&module);
                for entry in &module.entry_points {
                    staged(&module, &info, entry.stage, &entry.name, &[]);
                }
            }
        }
    }
}
