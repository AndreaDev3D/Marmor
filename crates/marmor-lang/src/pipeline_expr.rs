//! Lists and conditions as Python writes them:
//! `[expr for x, y in list if x > 0]`, `a if x > 0 else b`, `list[i]`.
//!
//! The evaluator reads tokens and computes at once, so a part that must not run (the branch not
//! taken, the rest of an `and` that is already false) is stepped over by its brackets.

use super::{whole_int, Parser, Tok, Val, MAX_COMP_ITERS, MAX_TOTAL_COMP_STEPS};

/// What `for` writes an item to: `i`, `x, y`, `i, (x, y)`.
enum Target {
    Name(String),
    Group(Vec<Target>),
}

impl Target {
    fn names<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Target::Name(n) => out.push(n),
            Target::Group(g) => g.iter().for_each(|t| t.names(out)),
        }
    }
}

/// The brackets, body and clauses of one comprehension, as token positions.
struct Comp<'c> {
    body: usize,
    first_for: usize,
    ctx: &'c str,
}

fn word(t: &Tok, w: &str) -> bool {
    matches!(t, Tok::Ident(s) if s == w)
}

/// Is a comparison at the end of `out` part of a condition (after `if`, not yet at its `else`)?
/// Elsewhere comparisons are written inside selector strings.
pub(super) fn in_condition(out: &[(Tok, usize)]) -> bool {
    let mut depth = 0usize;
    for (t, _) in out.iter().rev() {
        match t {
            Tok::RParen | Tok::RBracket => depth += 1,
            Tok::LParen | Tok::LBracket => depth = depth.saturating_sub(1),
            Tok::Comma | Tok::Newline | Tok::Eq | Tok::Pipe if depth == 0 => return false,
            Tok::Ident(s) if depth == 0 && matches!(s.as_str(), "else" | "for" | "in") => return false,
            Tok::Ident(s) if depth == 0 && s == "if" => return true,
            _ => {}
        }
    }
    false
}

pub(super) fn uses_if(toks: &[(Tok, usize)]) -> bool {
    toks.iter().any(|(t, _)| word(t, "if"))
}

fn kind(v: &Val) -> &'static str {
    match v {
        Val::Num(_) => "a number",
        Val::Bool(_) => "true or false",
        Val::Str(_) => "a string",
        Val::List(_) => "a list",
        Val::Mesh(_) => "a part",
        Val::Sdf(_) => "a distance field",
    }
}

/// `items[from:to:step]` as Python has it: bounds past the ends are cut to them, `step` may be negative.
fn slice(items: Vec<Val>, [from, to, step]: [Option<i64>; 3]) -> Result<Val, String> {
    let n = items.len() as i64;
    let step = step.unwrap_or(1);
    if step == 0 {
        return Err("a slice cannot have a step of 0".into());
    }
    // The places a bound can take: 0..=n going up, -1..=n-1 going down.
    let (low, high) = if step > 0 { (0, n) } else { (-1, n - 1) };
    let bound = |b: Option<i64>, open: i64| b.map_or(open, |b| if b < 0 { b + n } else { b }.clamp(low, high));
    let (mut k, end) = if step > 0 { (bound(from, 0), bound(to, n)) } else { (bound(from, n - 1), bound(to, -1)) };
    let mut items: Vec<Option<Val>> = items.into_iter().map(Some).collect();
    let mut out = Vec::new();
    while if step > 0 { k < end } else { k > end } {
        out.extend(items[k as usize].take());
        k = k.saturating_add(step);
    }
    Ok(Val::List(out))
}

impl Parser<'_> {
    /// The first token from `at` on, outside brackets opened after `at`, that `stop` accepts or
    /// that ends the expression around it (`,`, a closing bracket, the end of the line).
    fn scan(&self, at: usize, stop: impl Fn(&Tok) -> bool) -> usize {
        let mut depth = 0usize;
        for (k, (t, _)) in self.toks.iter().enumerate().skip(at) {
            match t {
                Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket if depth > 0 => depth -= 1,
                Tok::RParen | Tok::RBracket | Tok::Eof => return k,
                Tok::Comma | Tok::Newline if depth == 0 => return k,
                t if depth == 0 && stop(t) => return k,
                _ => {}
            }
        }
        self.toks.len() - 1
    }

    /// `a if condition else b` starting here: its value, or `None` when there is no `if`.
    pub(super) fn parse_choice(&mut self) -> Option<Result<Val, String>> {
        let start = self.pos;
        let at = self.scan(start, |t| word(t, "if") || word(t, "for"));
        if !word(&self.toks[at].0, "if") {
            return None;
        }
        Some(self.choose(start, at))
    }

    fn choose(&mut self, start: usize, at: usize) -> Result<Val, String> {
        self.enter()?;
        self.pos = at + 1;
        let yes = self.parse_condition()?;
        let line = self.line();
        if !word(self.peek(), "else") {
            return Err(format!("line {line}: expected 'else' after the condition, got {}: write a if condition else b", self.peek().describe()));
        }
        let other = self.pos + 1;
        let end = self.scan(other, |t| word(t, "for"));
        let (from, to) = if yes { (start, at) } else { (other, end) };
        self.pos = from;
        let v = if yes { self.parse_piped()? } else { self.parse_pipe()? };
        if self.pos != to {
            return Err(format!("line {}: unexpected {} in 'a if condition else b'", self.line(), self.peek().describe()));
        }
        self.pos = end;
        self.leave();
        Ok(v)
    }

    /// `i % 2 == 0 and not (x < 1 or x > 3)`.
    fn parse_condition(&mut self) -> Result<bool, String> {
        self.enter()?;
        let mut any = false;
        loop {
            // One run of `and`.
            let mut all;
            loop {
                all = self.parse_test()?;
                if !word(self.peek(), "and") {
                    break;
                }
                if !all {
                    self.pos = self.scan(self.pos, |t| ["or", "else", "if", "for"].iter().any(|w| word(t, w)));
                    break;
                }
                self.bump();
            }
            any |= all;
            if !word(self.peek(), "or") {
                break;
            }
            if any {
                self.pos = self.scan(self.pos, |t| ["else", "if", "for"].iter().any(|w| word(t, w)));
                break;
            }
            self.bump();
        }
        self.leave();
        Ok(any)
    }

    fn parse_test(&mut self) -> Result<bool, String> {
        let line = self.line();
        if word(self.peek(), "not") {
            self.bump();
            self.enter()?;
            let v = self.parse_test()?;
            self.leave();
            return Ok(!v);
        }
        if matches!(self.peek(), Tok::LParen) && self.opens_condition() {
            self.bump();
            let v = self.parse_condition()?;
            self.expect(&Tok::RParen)?;
            return Ok(v);
        }
        let mut a = self.parse_add()?;
        if !matches!(self.peek(), Tok::Cmp(_)) {
            return a.as_bool(&format!("line {line}: condition"));
        }
        let mut ok = true;
        while let Tok::Cmp(op) = *self.peek() {
            self.bump();
            let b = self.parse_add()?;
            ok &= compare(&a, op, &b).ok_or_else(|| format!("line {line}: '{op}' cannot compare {} with {}", kind(&a), kind(&b)))?;
            a = b;
        }
        Ok(ok)
    }

    /// Does the bracket here hold a condition, `(x < 1 or x > 3)`, and not a number, `(x+1)*2`?
    fn opens_condition(&self) -> bool {
        let inside = self.pos + 1;
        let end = self.scan(inside, |t| matches!(t, Tok::Cmp(_)) || ["and", "or", "not", "if"].iter().any(|w| word(t, w)));
        // `(a if c else b) > 1` is a value.
        !matches!(self.toks[end].0, Tok::RParen | Tok::Comma | Tok::Eof) && !word(&self.toks[end].0, "if")
    }

    /// `list[i]`, counted from 0, or from the end when negative.
    pub(super) fn parse_index(&mut self, of: Val) -> Result<Val, String> {
        let line = self.line();
        let ctx = format!("line {line}: [index]");
        let Val::List(mut items) = of else {
            return Err(format!("{ctx}: only a list has entries, this is {}", kind(&of)));
        };
        self.bump();
        let n = items.len() as i64;
        // Python's slice: `[from:to:step]`, each of them optional.
        let mut part: [Option<i64>; 3] = [None; 3];
        let mut colons = 0;
        while !matches!(self.peek(), Tok::RBracket) {
            if matches!(self.peek(), Tok::Colon) && colons < 2 {
                self.bump();
                colons += 1;
            } else if part[colons].is_none() {
                part[colons] = Some(whole_int(self.parse_pipe()?.as_num(&ctx)?, &ctx)?);
            } else {
                break;
            }
        }
        self.expect(&Tok::RBracket)?;
        if colons > 0 {
            return slice(items, part).map_err(|e| format!("{ctx}: {e}"));
        }
        let i = part[0].ok_or(format!("{ctx}: which entry? The first is [0], the last [-1]"))?;
        let k = if i < 0 { i + n } else { i };
        if k < 0 || k >= n {
            return Err(format!("{ctx}: entry {i} of a list of {n}"));
        }
        Ok(items.swap_remove(k as usize))
    }

    pub(super) fn parse_list_comp(&mut self, body: usize, first_for: usize, line: usize) -> Result<Val, String> {
        let ctx = format!("line {line}: list comprehension");
        if body == first_for {
            return Err(format!("{ctx}: missing expression before 'for'"));
        }
        let close = self.close_of(body);
        let mut out = Vec::new();
        self.comp_clause(&Comp { body, first_for, ctx: &ctx }, first_for, &mut out)?;
        self.pos = close;
        self.expect(&Tok::RBracket)?;
        Ok(Val::List(out))
    }

    /// The bracket that closes the list whose content starts at `at`.
    fn close_of(&self, at: usize) -> usize {
        let mut depth = 0usize;
        for (k, (t, _)) in self.toks.iter().enumerate().skip(at) {
            match t {
                Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket if depth > 0 => depth -= 1,
                Tok::RParen | Tok::RBracket => return k,
                _ => {}
            }
        }
        self.toks.len() - 1
    }

    /// One `for` or `if` at `at` and all that follow it; at the closing bracket, one entry.
    fn comp_clause(&mut self, c: &Comp, at: usize, out: &mut Vec<Val>) -> Result<(), String> {
        let ctx = c.ctx;
        self.enter()?;
        self.pos = at;
        if matches!(self.peek(), Tok::RBracket) {
            self.pos = c.body;
            let item = self.parse_pipe()?;
            if self.pos != c.first_for {
                return Err(format!("line {}: unexpected {} before 'for' in list comprehension", self.line(), self.peek().describe()));
            }
            out.push(item);
        } else if word(self.peek(), "if") {
            self.bump();
            if self.parse_condition()? {
                self.comp_clause(c, self.pos, out)?;
            }
        } else if word(self.peek(), "for") {
            self.bump();
            let target = self.parse_target(ctx)?;
            let mut names = Vec::new();
            target.names(&mut names);
            match self.bump() {
                Tok::Ident(ref s) if s == "in" => {}
                other => return Err(format!("{ctx}: expected 'in' after '{}', got {}", names.join(", "), other.describe())),
            }
            let items = self.parse_source(ctx)?;
            let next = self.pos;
            let before: Vec<Option<Val>> = names.iter().map(|n| self.vars.remove(*n)).collect();
            let res = items.into_iter().try_for_each(|item| {
                self.comp_steps += 1;
                if self.comp_steps > MAX_TOTAL_COMP_STEPS {
                    return Err(format!("{ctx}: total list comprehension iterations exceed limit ({MAX_TOTAL_COMP_STEPS})"));
                }
                self.bind(&target, item, ctx)?;
                self.comp_clause(c, next, out)
            });
            for (n, old) in names.iter().zip(before) {
                match old {
                    Some(v) => self.vars.insert((*n).to_string(), v),
                    None => self.vars.remove(*n),
                };
            }
            res?;
        } else {
            return Err(format!("{ctx}: expected 'for', 'if' or ']', got {}", self.peek().describe()));
        }
        self.leave();
        Ok(())
    }

    fn parse_target(&mut self, ctx: &str) -> Result<Target, String> {
        let mut group = Vec::new();
        loop {
            group.push(match self.bump() {
                Tok::Ident(s) if !matches!(s.as_str(), "for" | "in" | "if" | "else" | "def") => Target::Name(s),
                Tok::LParen => {
                    self.enter()?;
                    let t = self.parse_target(ctx)?;
                    self.leave();
                    self.expect(&Tok::RParen)?;
                    t
                }
                other => return Err(format!("{ctx}: expected loop variable name after 'for', got {}", other.describe())),
            });
            if !matches!(self.peek(), Tok::Comma) {
                break;
            }
            self.bump();
        }
        Ok(if group.len() == 1 { group.remove(0) } else { Target::Group(group) })
    }

    fn bind(&mut self, t: &Target, v: Val, ctx: &str) -> Result<(), String> {
        match (t, v) {
            (Target::Name(n), v) => {
                self.vars.insert(n.clone(), v);
                Ok(())
            }
            (Target::Group(g), Val::List(items)) if items.len() == g.len() => g.iter().zip(items).try_for_each(|(t, v)| self.bind(t, v, ctx)),
            (Target::Group(g), v) => {
                let got = if let Val::List(l) = &v { format!("a list of {}", l.len()) } else { kind(&v).to_string() };
                Err(format!("{ctx}: 'for' names {} values, but an entry is {got}", g.len()))
            }
        }
    }

    /// What a `for` runs over: `range(...)`, `enumerate(...)`, `zip(...)`, `reversed(...)` or a list.
    fn parse_source(&mut self, ctx: &str) -> Result<Vec<Val>, String> {
        let name = match (self.peek(), self.toks.get(self.pos + 1).map(|t| &t.0)) {
            (Tok::Ident(s), Some(Tok::LParen)) if matches!(s.as_str(), "range" | "enumerate" | "zip" | "reversed") && !self.macros.contains_key(s) => s.clone(),
            _ => {
                return match self.parse_add()? {
                    Val::List(l) => Ok(l),
                    other => Err(format!("{ctx}: expected range(...) or a list after 'in', got {}", kind(&other))),
                }
            }
        };
        if name == "range" {
            self.bump();
            return self.parse_range(ctx);
        }
        self.enter()?;
        self.pos += 2;
        let mut lists = vec![self.parse_source(ctx)?];
        let mut first = 0.0;
        while matches!(self.peek(), Tok::Comma) {
            self.bump();
            if name == "enumerate" {
                if word(self.peek(), "start") {
                    self.bump();
                    self.expect(&Tok::Eq)?;
                }
                first = self.parse_add()?.as_num(ctx)?;
            } else {
                lists.push(self.parse_source(ctx)?);
            }
        }
        self.expect(&Tok::RParen)?;
        self.leave();
        if name != "zip" && lists.len() > 1 {
            return Err(format!("{ctx}: {name}() takes one list"));
        }
        if name == "zip" {
            let n = lists.iter().map(Vec::len).min().unwrap_or(0);
            let mut its: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
            return Ok((0..n).map(|_| Val::List(its.iter_mut().filter_map(Iterator::next).collect())).collect());
        }
        let list = lists.remove(0);
        Ok(if name == "reversed" {
            list.into_iter().rev().collect()
        } else {
            list.into_iter().enumerate().map(|(i, v)| Val::List(vec![Val::Num(first + i as f64), v])).collect()
        })
    }

    fn parse_range(&mut self, ctx: &str) -> Result<Vec<Val>, String> {
        let (r_pos, r_kw) = self.parse_call_args()?;
        if !r_kw.is_empty() {
            return Err(format!("{ctx}: range() accepts positional arguments only"));
        }
        let b: Vec<i64> = r_pos.iter().map(|v| whole_int(v.as_num(ctx)?, ctx)).collect::<Result<_, String>>()?;
        let (start, stop, step) = match b[..] {
            [stop] => (0, stop, 1),
            [start, stop] => (start, stop, 1),
            [start, stop, step] => (start, stop, step),
            _ => return Err(format!("{ctx}: range() takes 1 to 3 arguments, got {}", b.len())),
        };
        if step == 0 {
            return Err(format!("{ctx}: range() step must not be 0"));
        }
        let count = if step > 0 { (stop - start + step - 1) / step } else { (start - stop - step - 1) / -step }.max(0);
        if count as usize > MAX_COMP_ITERS {
            return Err(format!("{ctx}: range count ({count}) exceeds limit ({MAX_COMP_ITERS})"));
        }
        Ok((0..count).map(|i| Val::Num((start + i * step) as f64)).collect())
    }
}

fn compare(a: &Val, op: &str, b: &Val) -> Option<bool> {
    let number = |v: &Val| match v {
        Val::Num(n) => Some(*n),
        Val::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    if let (Val::Str(a), Val::Str(b)) = (a, b) {
        return match op {
            "==" => Some(a == b),
            "!=" => Some(a != b),
            _ => None,
        };
    }
    let (a, b) = (number(a)?, number(b)?);
    Some(match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        "==" => a == b,
        _ => a != b,
    })
}
