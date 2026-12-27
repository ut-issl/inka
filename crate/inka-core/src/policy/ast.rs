//! The syntax tree of a policy file (`docs/en/design/policy-language.md`).
//!
//! The tree holds what the file says, with spans, and the comments attached to
//! what they are about. It decides nothing: whether a role is declared, a
//! phase listed or a predicate allowed under a label is for the checks that
//! read the tree.

use crate::source::{Span, Spanned};

/// A whole policy file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// The comment at the top of the file, when a blank line follows it. It is
    /// not part of any declaration.
    pub comment: Option<String>,
    pub declarations: Vec<Declaration>,
}

/// One declaration, with the comment attached to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub span: Span,
    pub comment: Option<String>,
    pub kind: DeclarationKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclarationKind {
    Role(Role),
    Phases(Phases),
    Current(Current),
    Rule(Box<Rule>),
}

/// An element of a list, with the comment attached to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry<T> {
    pub span: Span,
    pub value: T,
    pub comment: Option<String>,
}

/// `role <name> [for #tag ...] { <member>, ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    pub name: Spanned<String>,
    /// The tags the role is in charge of, without `#`.
    pub tags: Vec<Spanned<String>>,
    pub members: Vec<Entry<Member>>,
}

/// A member of a role, or the approver `including(...)` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Member {
    /// An approver name, written as an identifier or a string.
    Name(String),
    /// `id(<provider>:<number>)`: an account, as a certificate names it.
    Account { provider: String, number: String },
}

/// `phases { <phase>, ... }`, in their order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phases {
    pub phases: Vec<Entry<String>>,
}

/// `current <phase>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub phase: Spanned<String>,
}

/// `<label> <target> [held #tag ...] [when phase <op> <phase>] { ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub label: Spanned<Label>,
    pub target: Spanned<Target>,
    /// The tags after `held`, without `#`.
    pub held: Vec<Spanned<String>>,
    pub when: Option<Spanned<When>>,
    pub require: Option<Property<Expr>>,
    pub only: Option<Property<Vec<Entry<Filter>>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Accept,
    Resolved,
    Release,
    Hold,
}

/// What a rule applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Nodes, chosen by a selector.
    Nodes(Selector),
    /// The parts of the policy: `policy` and an optional part. `None` is every
    /// part.
    Policy(Option<Part>),
}

/// `[<mode>] <pattern> [#tag ...] [except <pattern>, ...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    pub mode: Option<Spanned<Mode>>,
    pub pattern: Spanned<Pattern>,
    /// Tags the node must all carry, without `#`.
    pub tags: Vec<Spanned<String>>,
    pub except: Vec<Entry<Pattern>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Objective,
    Structure,
    Bind,
    Fiat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pattern {
    /// `*`: every node.
    All,
    /// A full id, namespace-qualified as written (`power::bus_ok`).
    Id(String),
    /// `<namespace>::*`: every node under the namespace, nested ones
    /// included. The namespace is held as written, without the `::*`
    /// (`power::heritage`).
    Namespace(String),
}

/// The part of a policy an `accept policy` rule selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// `role <name>`, or `role *` (`None`) for every role.
    Role(Option<String>),
    Phases,
    Current,
    List,
    /// `rule [<pattern>] [#tag ...]`.
    Rule {
        pattern: Option<Pattern>,
        tags: Vec<String>,
    },
}

/// `when phase <op> <phase>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct When {
    pub compare: Compare,
    pub phase: Spanned<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    Less,
    LessEqual,
    Equal,
    GreaterEqual,
    Greater,
}

/// `require:` or `only:`, with the comment attached to the property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property<T> {
    pub span: Span,
    pub value: T,
    pub comment: Option<String>,
}

/// A requirement. `and` binds tighter than `or`; parentheses group. A
/// conjunction or disjunction has at least two operands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Atom(Spanned<Atom>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Atom {
    /// `any(n)`.
    Any(u32),
    /// `role(r)` or `role(r, n)`; `count` is `None` when not written.
    Role {
        name: String,
        count: Option<u32>,
    },
    /// `including(a)`, with the span of `a`.
    Including(Spanned<Member>),
    /// `owner(node)` or `owner(hold)`.
    Owner(Owner),
    Holder,
    Forbidden,
    /// `eval-clean`: the evaluation passed when the acceptance of the part
    /// `current` was recorded (`policy-language.md` → `eval-clean`).
    EvalClean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Node,
    Hold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// `fresh`, or `fresh(p)` with the phase.
    Fresh(Option<String>),
    Signed,
    /// `frontend(f, ...)`, the names as written.
    Frontend(Vec<String>),
}
