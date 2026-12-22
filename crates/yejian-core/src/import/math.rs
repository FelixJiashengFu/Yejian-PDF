//! Simple TeX formulas as styled text.
//!
//! Letters, scripts, fractions on one line and common symbols are set. A formula that needs
//! more than that keeps its source, which is still readable and can be copied.

use super::typeset::{Piece, Style};

const SYMBOLS: &[(&str, &str)] = &[
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("varepsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("varphi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Xi", "Ξ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
    ("times", " × "),
    ("cdot", " · "),
    ("div", " ÷ "),
    ("pm", " ± "),
    ("mp", " ∓ "),
    ("le", " ≤ "),
    ("leq", " ≤ "),
    ("ge", " ≥ "),
    ("geq", " ≥ "),
    ("ne", " ≠ "),
    ("neq", " ≠ "),
    ("approx", " ≈ "),
    ("equiv", " ≡ "),
    ("sim", " ∼ "),
    ("propto", " ∝ "),
    ("to", " → "),
    ("rightarrow", " → "),
    ("leftarrow", " ← "),
    ("Rightarrow", " ⇒ "),
    ("Leftrightarrow", " ⇔ "),
    ("rightleftharpoons", " ⇌ "),
    ("in", " ∈ "),
    ("notin", " ∉ "),
    ("subset", " ⊂ "),
    ("subseteq", " ⊆ "),
    ("cup", " ∪ "),
    ("cap", " ∩ "),
    ("emptyset", "∅"),
    ("forall", "∀"),
    ("exists", "∃"),
    ("infty", "∞"),
    ("partial", "∂"),
    ("nabla", "∇"),
    ("sum", "∑"),
    ("prod", "∏"),
    ("int", "∫"),
    ("ldots", "…"),
    ("cdots", "…"),
    ("dots", "…"),
    ("circ", "°"),
    ("degree", "°"),
    ("hbar", "ħ"),
    ("ell", "ℓ"),
    ("angle", "∠"),
    ("quad", "  "),
    ("qquad", "    "),
    ("left", ""),
    ("right", ""),
    ("displaystyle", ""),
    ("limits", ""),
];
const NAMES: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "ln", "log", "lg", "exp", "lim", "max", "min", "det", "deg", "dim", "gcd", "arg",
];

type Atoms = Vec<(String, i8, bool)>;

/// Deeper formulas keep their source. This also bounds the recursion.
const MAX_DEPTH: u8 = 32;

struct Tex<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    depth: u8,
    /// The next fraction belongs to a function such as `ln`.
    enclose: bool,
}

impl Tex<'_> {
    /// The name of the command that comes next.
    fn command_ahead(&self) -> Option<String> {
        let mut ahead = self.rest.clone().skip_while(|c| *c == ' ');
        (ahead.next()? == '\\').then(|| ahead.take_while(char::is_ascii_alphabetic).collect())
    }

    /// Whether what comes next multiplies the fraction before it. On one line, `a/b(c)`
    /// would read as a over b times c.
    fn factor_ahead(&self) -> bool {
        if let Some(name) = self.command_ahead() {
            return match SYMBOLS.iter().find(|(n, _)| *n == name) {
                Some((_, s)) => name == "left" || !s.is_empty() && !s.starts_with(' '),
                None => !name.is_empty(),
            };
        }
        self.rest
            .clone()
            .find(|c| *c != ' ')
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '(' | '[' | '{' | '^' | '_'))
    }

    /// One argument: a braced group, a command or a single character.
    fn argument(&mut self) -> Option<Atoms> {
        while self.rest.peek() == Some(&' ') {
            self.rest.next();
        }
        // `\sqrt\sqrt…` nests without braces, so arguments count as well as groups.
        self.depth = self.depth.checked_add(1).filter(|d| *d < MAX_DEPTH)?;
        let inner = match self.rest.next()? {
            '{' => self.list(true),
            c => self.atom(c),
        }?;
        self.depth -= 1;
        Some(inner)
    }

    fn list(&mut self, braced: bool) -> Option<Atoms> {
        self.depth = self.depth.checked_add(1).filter(|d| *d < MAX_DEPTH)?;
        let mut out = Atoms::new();
        loop {
            match self.rest.next() {
                None if braced => return None,
                Some('}') if !braced => return None,
                None | Some('}') => break,
                Some('{') => out.extend(self.list(true)?),
                Some(c) => out.extend(self.atom(c)?),
            }
        }
        self.depth -= 1;
        Some(out)
    }

    fn atom(&mut self, c: char) -> Option<Atoms> {
        let one = |s: &str| Some(vec![(s.to_owned(), 0, false)]);
        match c {
            '^' | '_' => {
                let script = if c == '^' { 1 } else { -1 };
                let mut inner = self.argument()?;
                for a in &mut inner {
                    a.1 = match (script, a.1) {
                        (_, 0) => script,
                        (1, -1) => 2,
                        (1, 1) => 3,
                        (-1, -1) => -2,
                        (-1, 1) => -3,
                        // Smaller than that cannot be read.
                        _ => return None,
                    };
                }
                Some(inner)
            }
            '\\' => {
                let mut name = String::new();
                while self.rest.peek().is_some_and(char::is_ascii_alphabetic) {
                    name.extend(self.rest.next());
                }
                if name.is_empty() {
                    return match self.rest.next()? {
                        ',' | ';' | ':' | ' ' => one(" "),
                        '!' => one(""),
                        c @ ('{' | '}' | '%' | '$' | '#' | '&' | '_') => one(&c.to_string()),
                        '|' => one("‖"),
                        _ => None,
                    };
                }
                if let Some((_, s)) = SYMBOLS.iter().find(|(n, _)| *n == name) {
                    return one(s);
                }
                if NAMES.contains(&name.as_str()) {
                    let space = if matches!(self.rest.peek(), Some('(' | '^' | '_')) {
                        ""
                    } else {
                        " "
                    };
                    self.enclose = self.command_ahead().is_some_and(|n| n.ends_with("frac"));
                    return one(&format!("{name}{space}"));
                }
                match name.as_str() {
                    "frac" | "dfrac" | "tfrac" => {
                        let enclose = std::mem::take(&mut self.enclose);
                        let (a, b) = (self.argument()?, self.argument()?);
                        let enclose = enclose || self.factor_ahead();
                        let mut out = Atoms::new();
                        if enclose {
                            out.push(("(".into(), 0, false));
                        }
                        out.extend(grouped(a));
                        out.push(("/".into(), 0, false));
                        out.extend(grouped(b));
                        if enclose {
                            out.push((")".into(), 0, false));
                        }
                        Some(out)
                    }
                    "sqrt" if self.rest.peek() != Some(&'[') => {
                        let mut out = vec![("√".to_owned(), 0, false)];
                        out.extend(grouped(self.argument()?));
                        Some(out)
                    }
                    "text" | "mathrm" | "operatorname" | "mbox" | "ce" => {
                        let mut inner = self.argument()?;
                        inner.iter_mut().for_each(|a| a.2 = false);
                        Some(inner)
                    }
                    _ => None,
                }
            }
            '&' | '~' | '%' => None,
            '-' => one("−"),
            '=' | '<' | '>' | '+' => one(&format!(" {c} ")),
            '\n' => one(" "),
            c => Some(vec![(c.to_string(), 0, c.is_ascii_alphabetic())]),
        }
    }
}

fn grouped(inner: Atoms) -> Atoms {
    let simple = inner
        .iter()
        .all(|a| a.0.chars().all(|c| c.is_alphanumeric()))
        && inner.iter().filter(|a| a.1 == 0).count() <= 1
        || inner
            .iter()
            .all(|a| a.0.chars().all(|c| c.is_ascii_digit()));
    if simple {
        return inner;
    }
    let mut out = vec![("(".to_owned(), 0, false)];
    out.extend(inner);
    out.push((")".into(), 0, false));
    out
}

pub(super) fn set(source: &str) -> Vec<Piece> {
    let mut tex = Tex {
        rest: source.trim().chars().peekable(),
        depth: 0,
        enclose: false,
    };
    let Some(atoms) = tex.list(false) else {
        let style = Style {
            mono: true,
            ..Style::default()
        };
        return vec![Piece::Text(source.trim().to_owned(), style)];
    };
    let mut out: Vec<(String, Style)> = Vec::new();
    for (text, script, italic) in atoms {
        let style = Style {
            script,
            italic,
            ..Style::default()
        };
        match out.last_mut() {
            Some((t, s)) if *s == style => t.push_str(&text),
            _ => out.push((text, style)),
        }
    }
    // Symbols bring their own spaces; the source may have had some too.
    let mut blank = true;
    for (text, _) in &mut out {
        let mut tidy = String::with_capacity(text.len());
        for c in text.chars() {
            if c != ' ' || !blank {
                tidy.push(c);
            }
            blank = c == ' ';
        }
        *text = tidy;
    }
    out.into_iter().map(|(t, s)| Piece::Text(t, s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(source: &str) -> String {
        set(source)
            .into_iter()
            .map(|p| match p {
                Piece::Text(t, s) if s.mono => format!("`{t}`"),
                Piece::Text(t, s) if s.script != 0 => {
                    let mark = ["_^", "__", "_", "", "^", "^_", "^^"][(s.script + 3) as usize];
                    format!("{mark}[{t}]")
                }
                Piece::Text(t, _) => t,
                _ => String::new(),
            })
            .collect()
    }

    #[test]
    fn sets_simple_formulas_and_keeps_the_source_of_others() {
        assert_eq!(show("E = mc^2"), "E = mc^[2]");
        assert_eq!(
            show(r"\int_0^1 x^2 dx = \frac{1}{3}"),
            "∫_[0]^[1] x^[2] dx = 1/3"
        );
        assert_eq!(show(r"\frac{a+b}{2\pi}"), "(a + b)/(2π)");
        assert_eq!(
            show(r"\text{H}_2\text{O} \rightarrow \sin(x)"),
            "H_[2]O → sin(x)"
        );
        assert_eq!(
            show(r"k = A e^{-\frac{E_a}{RT}}"),
            "k = A e^[−]^[E]^_[a]^[/(]^[RT]^[)]"
        );
        assert_eq!(show("x_{n^2}"), "x_[n]_^[2]");
        assert_eq!(
            show(r"\ln\frac{a}{b} = \frac{c}{R}\left(\frac{1}{T} - \frac{1}{2}\right)"),
            "ln (a/b) = (c/R)(1/T − 1/2)"
        );
        assert_eq!(
            show(r"\frac{1}{2} \alpha x \cdot \frac{a}{b} \times 2"),
            "(1/2) α x · a/b × 2"
        );
        for hard in [
            r"\begin{matrix}1&2\end{matrix}",
            "x^{y^{z^2}}",
            r"\frac{1}",
            "}",
            "{a",
            r"\unknown",
        ] {
            assert_eq!(show(hard), format!("`{hard}`"));
        }
        for nest in ["{", r"\sqrt", "^", r"\frac"] {
            let deep = nest.repeat(100_000) + "x";
            assert_eq!(show(&deep), format!("`{deep}`"));
        }
        assert_eq!(show(r"\sqrt\sqrt x"), "√(√x)");
    }
}
