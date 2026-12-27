use super::ast::{
    Atom, Compare, DeclarationKind, Expr, Filter, Label, Member, Mode, Owner, Part, Pattern, Rule,
    Target,
};
use super::{Parse, parse};
use crate::source::SourceMap;

fn parse_str(input: &str) -> Parse {
    let mut map = SourceMap::new();
    let file_id = map.add_file("test.inkapolicy".into(), input.to_owned());
    parse(file_id, input)
}

fn parse_clean(input: &str) -> Parse {
    let parse = parse_str(input);
    assert!(
        parse.errors.is_empty(),
        "unexpected errors: {:?}",
        parse.errors
    );
    parse
}

fn only_rule(parse: &Parse) -> &Rule {
    match &parse.policy.declarations[..] {
        [declaration] => match &declaration.kind {
            DeclarationKind::Rule(rule) => rule,
            other => panic!("expected a rule, got {other:?}"),
        },
        other => panic!("expected one declaration, got {other:?}"),
    }
}

/// The first error's message and its position as `(line, column)`, both
/// zero-based.
fn first_error(input: &str) -> (String, (usize, usize)) {
    let parse = parse_str(input);
    let error = parse.errors.first().expect("the input should not parse");
    let span = error.span.expect("the error should have a position");
    let line = input[..span.start].matches('\n').count();
    let column = span.start - input[..span.start].rfind('\n').map_or(0, |index| index + 1);
    (error.message.clone(), (line, column))
}

fn atom(value: Atom) -> impl Fn(&Expr) -> bool {
    move |expr| matches!(expr, Expr::Atom(atom) if atom.value == value)
}

/// Whether an expression is `including(...)` of `member`, wherever it is
/// written.
fn including(member: Member) -> impl Fn(&Expr) -> bool {
    move |expr| {
        matches!(
            expr,
            Expr::Atom(atom) if matches!(&atom.value, Atom::Including(named) if named.value == member)
        )
    }
}

const EVERY_FORM: &str = r#"
role power-lead for #power #eps { alice, bob, }
role safety { "carol@example.com", id(github:583231) }
phases { draft, pdr, cdr }
current pdr

accept policy {
    require: role(safety)
}
accept policy role power-lead { require: role(power-lead) }
accept policy role * { require: any(1) }
accept policy phases { require: any(1) }
accept policy current { require: any(1) }
accept policy list { require: any(1) }
accept policy rule heritage_bus #power { require: any(1) }
accept structure * #power except heritage_bus, power::legacy {
    require: any(2) and role(power-lead, 1)
}
accept bind { require: forbidden }
resolved * #safety when phase >= cdr {
    require: (role(safety) or including(dave)) and including(id(google:42))
    only: fresh, fresh(pdr), signed, frontend(browser, serve, review, review-args)
}
release * held #safety when phase < cdr {
    require: holder or owner(node) or owner(hold)
}
hold * #safety { only: signed }
accept fiat * when phase == draft { require: forbidden }
accept * when phase <= pdr { require: any(1) }
accept * when phase > draft { require: any(1) }
"#;

#[test]
fn reads_every_form_of_the_grammar() {
    // Arrange & Act
    let parse = parse_clean(EVERY_FORM);

    // Assert
    let kinds: Vec<&DeclarationKind> = parse.policy.declarations.iter().map(|d| &d.kind).collect();
    assert_eq!(kinds.len(), 19);

    let DeclarationKind::Role(lead) = kinds[0] else {
        panic!("expected a role");
    };
    assert_eq!(lead.name.value, "power-lead");
    let tags: Vec<&str> = lead.tags.iter().map(|tag| tag.value.as_str()).collect();
    assert_eq!(tags, ["power", "eps"]);
    assert_eq!(lead.members.len(), 2);

    let DeclarationKind::Role(safety) = kinds[1] else {
        panic!("expected a role");
    };
    let members: Vec<&Member> = safety.members.iter().map(|entry| &entry.value).collect();
    assert_eq!(
        members,
        [
            &Member::Name("carol@example.com".into()),
            &Member::Account {
                provider: "github".into(),
                number: "583231".into()
            },
        ]
    );

    let DeclarationKind::Phases(phases) = kinds[2] else {
        panic!("expected phases");
    };
    let names: Vec<&str> = phases
        .phases
        .iter()
        .map(|entry| entry.value.as_str())
        .collect();
    assert_eq!(names, ["draft", "pdr", "cdr"]);
    let DeclarationKind::Current(current) = kinds[3] else {
        panic!("expected current");
    };
    assert_eq!(current.phase.value, "pdr");

    let parts: Vec<Option<Part>> = kinds[4..11]
        .iter()
        .map(|kind| match kind {
            DeclarationKind::Rule(rule) => match &rule.target.value {
                Target::Policy(part) => part.clone(),
                Target::Nodes(_) => panic!("expected a rule on the policy"),
            },
            _ => panic!("expected a rule"),
        })
        .collect();
    assert_eq!(
        parts,
        [
            None,
            Some(Part::Role(Some("power-lead".into()))),
            Some(Part::Role(None)),
            Some(Part::Phases),
            Some(Part::Current),
            Some(Part::List),
            Some(Part::Rule {
                pattern: Some(Pattern::Id("heritage_bus".into())),
                tags: vec!["power".into()],
            }),
        ]
    );
}

#[test]
fn reads_a_selector_with_mode_tags_and_exceptions() {
    // Arrange & Act
    let parse = parse_clean(
        "accept structure * #power except heritage_bus, power::legacy { require: any(2) }",
    );

    // Assert
    let rule = only_rule(&parse);
    assert_eq!(rule.label.value, Label::Accept);
    let Target::Nodes(selector) = &rule.target.value else {
        panic!("expected a selector");
    };
    assert_eq!(
        selector.mode.as_ref().map(|mode| mode.value),
        Some(Mode::Structure)
    );
    assert_eq!(selector.pattern.value, Pattern::All);
    assert_eq!(selector.tags[0].value, "power");
    let except: Vec<&Pattern> = selector.except.iter().map(|entry| &entry.value).collect();
    assert_eq!(
        except,
        [
            &Pattern::Id("heritage_bus".into()),
            &Pattern::Id("power::legacy".into())
        ]
    );
}

#[test]
fn reads_a_namespace_in_a_selector_after_except_and_in_a_part() {
    // Arrange & Act
    let parse = parse_clean(
        "release fiat power::* #eps except power::heritage::*, power::bus { require: holder }\n\
         accept policy rule power::eps::* { require: any(1) }",
    );

    // Assert: the namespace is held without its `::*`, and the span covers
    // the whole pattern.
    let rules: Vec<&Rule> = parse
        .policy
        .declarations
        .iter()
        .map(|declaration| match &declaration.kind {
            DeclarationKind::Rule(rule) => &**rule,
            other => panic!("expected a rule, got {other:?}"),
        })
        .collect();
    let Target::Nodes(selector) = &rules[0].target.value else {
        panic!("expected a selector");
    };
    assert_eq!(
        selector.mode.as_ref().map(|mode| mode.value),
        Some(Mode::Fiat)
    );
    assert_eq!(selector.pattern.value, Pattern::Namespace("power".into()));
    assert_eq!(
        (selector.pattern.span.start, selector.pattern.span.end),
        (13, 21)
    );
    assert_eq!(selector.tags[0].value, "eps");
    let except: Vec<&Pattern> = selector.except.iter().map(|entry| &entry.value).collect();
    assert_eq!(
        except,
        [
            &Pattern::Namespace("power::heritage".into()),
            &Pattern::Id("power::bus".into())
        ]
    );
    assert_eq!(
        rules[1].target.value,
        Target::Policy(Some(Part::Rule {
            pattern: Some(Pattern::Namespace("power::eps".into())),
            tags: Vec::new(),
        }))
    );
}

#[test]
fn reads_a_clause_word_before_a_double_colon_as_a_segment_of_an_id() {
    // Arrange & Act: after a mode, and after `policy rule`.
    for rule in [
        "accept structure when::* { require: any(1) }",
        "accept policy rule when::* { require: any(1) }",
        "accept structure held::bus { require: any(1) }",
        "accept * except except::* { require: any(1) }",
    ] {
        let parse = parse_clean(rule);

        // Assert: it prints as it was written.
        assert_eq!(
            super::print::policy(&parse.policy, false).lines().next(),
            Some(rule.split(" {").next().expect("a heading").to_owned() + " {").as_deref(),
            "{rule}"
        );
    }
}

#[test]
fn reads_a_mode_word_before_a_namespace_as_the_namespace() {
    // Arrange & Act: no pattern follows `structure`, so it is no mode.
    let parse = parse_clean("accept structure::* { require: any(1) }");

    // Assert
    let Target::Nodes(selector) = &only_rule(&parse).target.value else {
        panic!("expected a selector");
    };
    assert_eq!(selector.mode, None);
    assert_eq!(
        selector.pattern.value,
        Pattern::Namespace("structure".into())
    );
}

#[test]
fn reads_a_mode_word_alone_as_a_node_id() {
    // Arrange & Act
    let parse = parse_clean("accept bind { require: any(1) }");

    // Assert
    let Target::Nodes(selector) = &only_rule(&parse).target.value else {
        panic!("expected a selector");
    };
    assert_eq!(selector.mode, None);
    assert_eq!(selector.pattern.value, Pattern::Id("bind".into()));
}

#[test]
fn binds_and_tighter_than_or() {
    // Arrange & Act
    let parse = parse_clean("accept * { require: holder or forbidden and any(2) }");

    // Assert
    let require = &only_rule(&parse).require.as_ref().expect("a require").value;
    let Expr::Or(operands) = require else {
        panic!("expected a disjunction, got {require:?}");
    };
    assert!(atom(Atom::Holder)(&operands[0]));
    let Expr::And(conjuncts) = &operands[1] else {
        panic!("expected a conjunction, got {:?}", operands[1]);
    };
    assert!(atom(Atom::Forbidden)(&conjuncts[0]));
    assert!(atom(Atom::Any(2))(&conjuncts[1]));
}

#[test]
fn reads_eval_clean_as_a_predicate_of_one_word() {
    // Arrange & Act
    let parse = parse_clean("accept policy current { require: eval-clean and role(chief) }");

    // Assert: the hyphen is of the word, as in the name of a role.
    let rule = only_rule(&parse);
    assert_eq!(rule.target.value, Target::Policy(Some(Part::Current)));
    let require = &rule.require.as_ref().expect("a require").value;
    let Expr::And(conjuncts) = require else {
        panic!("expected a conjunction, got {require:?}");
    };
    assert!(atom(Atom::EvalClean)(&conjuncts[0]));
    assert!(matches!(
        &conjuncts[1],
        Expr::Atom(atom) if matches!(&atom.value, Atom::Role { name, count: None } if name == "chief")
    ));
    // It takes no argument.
    let (message, at) = first_error("accept policy current { require: eval-clean(1) }");
    assert_eq!(
        (message.as_str(), at),
        ("expected `require:`, `only:` or `}`, found `(`", (0, 43))
    );
}

#[test]
fn groups_with_parentheses() {
    // Arrange & Act
    let parse = parse_clean("accept * { require: (holder or forbidden) and owner(hold) }");

    // Assert
    let require = &only_rule(&parse).require.as_ref().expect("a require").value;
    let Expr::And(conjuncts) = require else {
        panic!("expected a conjunction, got {require:?}");
    };
    assert!(matches!(&conjuncts[0], Expr::Or(operands) if operands.len() == 2));
    assert!(atom(Atom::Owner(Owner::Hold))(&conjuncts[1]));
}

#[test]
fn reads_role_counts_and_members_in_predicates() {
    // Arrange & Act
    let parse = parse_clean(
        "accept * { require: role(chief) and role(lead, 2) and including(\"a@b.c\") and including(id(github:7)) }",
    );

    // Assert
    let Some(Expr::And(conjuncts)) = only_rule(&parse).require.as_ref().map(|r| &r.value) else {
        panic!("expected a conjunction");
    };
    assert!(atom(Atom::Role {
        name: "chief".into(),
        count: None
    })(&conjuncts[0]));
    assert!(atom(Atom::Role {
        name: "lead".into(),
        count: Some(2)
    })(&conjuncts[1]));
    assert!(including(Member::Name("a@b.c".into()))(&conjuncts[2]));
    assert!(including(Member::Account {
        provider: "github".into(),
        number: "7".into()
    })(&conjuncts[3]));
}

#[test]
fn reads_filters_held_and_when() {
    // Arrange & Act
    let parse = parse_clean(
        "release * held #safety #eps when phase >= cdr { require: holder only: fresh(pdr), signed, frontend(serve, review-args) }",
    );

    // Assert
    let rule = only_rule(&parse);
    assert_eq!(rule.label.value, Label::Release);
    let held: Vec<&str> = rule.held.iter().map(|tag| tag.value.as_str()).collect();
    assert_eq!(held, ["safety", "eps"]);
    let when = &rule.when.as_ref().expect("a when").value;
    assert_eq!(when.compare, Compare::GreaterEqual);
    assert_eq!(when.phase.value, "cdr");
    let filters: Vec<&Filter> = rule
        .only
        .as_ref()
        .expect("an only")
        .value
        .iter()
        .map(|entry| &entry.value)
        .collect();
    assert_eq!(
        filters,
        [
            &Filter::Fresh(Some("pdr".into())),
            &Filter::Signed,
            &Filter::Frontend(vec!["serve".into(), "review-args".into()]),
        ]
    );
}

#[test]
fn reads_a_hold_rule_without_require() {
    // Arrange & Act
    let parse = parse_clean("hold * #safety { only: signed }");

    // Assert
    let rule = only_rule(&parse);
    assert_eq!(rule.label.value, Label::Hold);
    assert!(rule.require.is_none());
    assert_eq!(rule.only.as_ref().map(|only| only.value.len()), Some(1));
}

#[test]
fn attaches_comments_to_declarations_properties_and_entries() {
    // Arrange
    let input = "\
// About the whole file.

// Who leads power.
role lead {
    // The first lead.
    alice, // still a lead
    bob
}

accept * {
    // Why two.
    require: any(2)
    only:
        // Only at CDR.
        fresh(cdr),
        signed // no names alone
}
// After everything.
";

    // Act
    let parse = parse_clean(input);

    // Assert
    let policy = &parse.policy;
    assert_eq!(
        policy.comment.as_deref(),
        Some("About the whole file.\nAfter everything.")
    );
    let role_declaration = &policy.declarations[0];
    assert_eq!(
        role_declaration.comment.as_deref(),
        Some("Who leads power.")
    );
    let DeclarationKind::Role(role) = &role_declaration.kind else {
        panic!("expected a role");
    };
    assert_eq!(
        role.members[0].comment.as_deref(),
        Some("The first lead.\nstill a lead")
    );
    assert_eq!(role.members[1].comment, None);

    let DeclarationKind::Rule(accept_rule) = &policy.declarations[1].kind else {
        panic!("expected a rule");
    };
    assert_eq!(policy.declarations[1].comment, None);
    assert_eq!(
        accept_rule
            .require
            .as_ref()
            .and_then(|r| r.comment.as_deref()),
        Some("Why two.")
    );
    let only = accept_rule.only.as_ref().expect("an only");
    assert_eq!(only.value[0].comment.as_deref(), Some("Only at CDR."));
    assert_eq!(only.value[1].comment.as_deref(), Some("no names alone"));
}

#[test]
fn reports_each_kind_of_syntax_error_with_its_position() {
    let cases: [(&str, &str, (usize, usize)); 13] = [
        (
            "role lead { alice bob }",
            "expected `,` or `}`, found `bob`",
            (0, 18),
        ),
        (
            "rules * { require: any(1) }",
            "expected a declaration (`role`, `phases`, `current`, `accept`, `resolved`, `release` or `hold`), found `rules`",
            (0, 0),
        ),
        (
            "accept * {\n  require: anybody(1)\n}",
            "expected a predicate (`any`, `role`, `including`, `owner`, `holder`, `forbidden` or `eval-clean`), found `anybody`",
            (1, 11),
        ),
        (
            "accept * { require: any(two) }",
            "expected a number, found `two`",
            (0, 24),
        ),
        (
            "accept * { require: any(1) only: stale }",
            "expected a filter (`fresh`, `signed` or `frontend(...)`), found `stale`",
            (0, 33),
        ),
        (
            "accept * { require: any(1) require: any(2) }",
            "`require:` is written twice",
            (0, 27),
        ),
        (
            "accept * when stage >= cdr { require: any(1) }",
            "expected `phase` after `when`",
            (0, 14),
        ),
        (
            "accept * when phase => cdr { require: any(1) }",
            "expected `==`, found a lone `=`",
            (0, 20),
        ),
        (
            "release policy { require: holder }",
            "only an `accept` rule can apply to the policy",
            (0, 8),
        ),
        (
            "accept power:: { require: any(1) }",
            "expected an id or `*` after `::`, found `{`",
            (0, 15),
        ),
        (
            "accept power::*::bus { require: any(1) }",
            "expected `{` to open the body of the rule, found `::`",
            (0, 15),
        ),
        (
            "accept * { require: owner(rule) }",
            "expected `node` or `hold`, found `rule`",
            (0, 26),
        ),
        (
            "role lead { alice",
            "expected `,` or `}`, found the end of the file",
            (0, 17),
        ),
    ];
    for (input, message, position) in cases {
        // Act
        let actual = first_error(input);

        // Assert
        assert_eq!(actual, (message.to_owned(), position), "for {input:?}");
    }
}

#[test]
fn keeps_reading_after_a_broken_declaration() {
    // Arrange
    let input = "\
accept * { require: any( }
role lead { alice }
current { }
phases { draft, cdr }
";

    // Act
    let parse = parse_str(input);

    // Assert
    assert_eq!(parse.errors.len(), 2, "{:?}", parse.errors);
    let kinds: Vec<&DeclarationKind> = parse.policy.declarations.iter().map(|d| &d.kind).collect();
    assert!(matches!(
        kinds[..],
        [DeclarationKind::Role(_), DeclarationKind::Phases(_)]
    ));
}

#[test]
fn reports_further_validation_errors_with_their_position_and_goes_on() {
    let cases: [(&str, &str, (usize, usize)); 5] = [
        (
            "phases { }\ncurrent draft",
            "`phases` lists no phase",
            (0, 9),
        ),
        (
            "role lead for { a }\ncurrent draft",
            "expected a tag after `for`",
            (0, 14),
        ),
        (
            "release * held when phase < cdr { require: holder }\ncurrent draft",
            "expected a tag after `held`",
            (0, 15),
        ),
        (
            "hold * { only: signed only: signed }\ncurrent draft",
            "`only:` is written twice",
            (0, 22),
        ),
        (
            "accept * { require: any(4294967296) }\ncurrent draft",
            "the number `4294967296` is too large",
            (0, 24),
        ),
    ];
    for (input, message, position) in cases {
        // Act
        let parse = parse_str(input);

        // Assert
        assert_eq!(
            first_error(input),
            (message.to_owned(), position),
            "for {input:?}"
        );
        assert!(
            matches!(
                parse.policy.declarations.last().map(|d| &d.kind),
                Some(DeclarationKind::Current(_))
            ),
            "the declaration after the error is read, for {input:?}"
        );
    }
}

#[test]
fn accepts_the_largest_count() {
    // Act
    let parse = parse_clean("accept * { require: any(4294967295) }");

    // Assert
    let require = &only_rule(&parse).require.as_ref().expect("a require").value;
    assert!(atom(Atom::Any(u32::MAX))(require));
}

#[test]
fn reads_the_declarations_around_a_lexical_error() {
    // Act
    let parse = parse_str("role good { alice }\naccept * when phase = cdr {}\ncurrent draft");

    // Assert
    assert_eq!(parse.errors.len(), 2, "{:?}", parse.errors);
    assert_eq!(parse.errors[0].message, "expected `==`, found a lone `=`");
    let kinds: Vec<&DeclarationKind> = parse.policy.declarations.iter().map(|d| &d.kind).collect();
    assert!(matches!(
        kinds[..],
        [DeclarationKind::Role(_), DeclarationKind::Current(_)]
    ));
}

#[test]
fn keeps_the_comments_of_a_broken_declaration_on_the_file() {
    // Act
    let parse = parse_str("// rationale\nrole lead { alice bob }\ncurrent draft");

    // Assert
    assert_eq!(parse.policy.comment.as_deref(), Some("rationale"));
    assert_eq!(parse.policy.declarations[0].comment, None);
}

#[test]
fn reads_clause_words_as_ids_where_an_id_is_required() {
    // Act
    let parse = parse_clean("accept held except when, except { require: any(1) }");

    // Assert
    let Target::Nodes(selector) = &only_rule(&parse).target.value else {
        panic!("expected a selector");
    };
    assert_eq!(selector.pattern.value, Pattern::Id("held".into()));
    let except: Vec<&Pattern> = selector.except.iter().map(|entry| &entry.value).collect();
    assert_eq!(
        except,
        [&Pattern::Id("when".into()), &Pattern::Id("except".into())]
    );
}

#[test]
fn reports_a_missing_brace_at_the_end_of_the_file() {
    // Act & Assert
    assert_eq!(
        first_error("role lead { alice\n\n"),
        (
            "expected `,` or `}`, found the end of the file".to_owned(),
            (2, 0)
        )
    );
}

mod canonical_form {
    use super::super::canonical::{Canonical, canonical};
    use super::super::print;
    use super::parse_clean;

    fn canon(input: &str) -> Canonical {
        canonical(&parse_clean(input).policy)
    }

    fn part_hash(canonical: &Canonical, name: &str) -> String {
        canonical
            .parts
            .iter()
            .find(|part| part.name == name)
            .unwrap_or_else(|| panic!("no part {name} in {:?}", canonical.parts))
            .hash
            .to_string()
    }

    const BASE: &str = "\
role lead { alice, bob }
phases { draft, cdr }
current draft
accept * #power { require: any(2) and role(lead) }
";

    #[test]
    fn layout_and_the_order_of_lists_do_not_change_it() {
        // Arrange
        let reordered = "\
accept   * #power {
  require:
     role(lead, 1) and any(2)
}
current draft
role lead {bob,alice,}
phases { draft, cdr }
";

        // Act
        let base = canon(BASE);
        let other = canon(reordered);

        // Assert
        assert_eq!(base.text, other.text);
        assert_eq!(base.version, other.version);
        assert_eq!(base.parts, other.parts);
    }

    #[test]
    fn a_change_of_meaning_or_of_a_comment_changes_the_version() {
        // Arrange
        let changed_meaning = BASE.replace("any(2)", "any(3)");
        let changed_comment = format!("// Two leads now.\n{BASE}");

        // Act
        let base = canon(BASE);

        // Assert
        assert_ne!(base.version, canon(&changed_meaning).version);
        assert_ne!(base.version, canon(&changed_comment).version);
    }

    #[test]
    fn the_order_of_phases_is_kept() {
        // Act
        let swapped = canon(&BASE.replace("phases { draft, cdr }", "phases { cdr, draft }"));

        // Assert
        assert_ne!(canon(BASE).version, swapped.version);
        assert!(swapped.text.contains("phases { cdr, draft }"));
    }

    #[test]
    fn editing_a_body_changes_that_part_only() {
        // Arrange
        let edited = BASE.replace("{ alice, bob }", "{ alice, bob, carol }");

        // Act
        let base = canon(BASE);
        let other = canon(&edited);

        // Assert
        for part in &base.parts {
            let changed = part_hash(&other, &part.name) != part.hash.to_string();
            assert_eq!(changed, part.name == "role:lead", "part {}", part.name);
        }
    }

    #[test]
    fn adding_removing_or_renaming_a_declaration_changes_the_list() {
        // Arrange
        let added = format!("{BASE}role chief {{ dave }}\n");
        let removed = BASE.replace("current draft\n", "");
        let renamed = BASE.replace("accept * #power", "accept * #thermal");

        // Act
        let list = part_hash(&canon(BASE), "list");

        // Assert
        for other in [added, removed, renamed] {
            assert_ne!(part_hash(&canon(&other), "list"), list, "for {other:?}");
        }
    }

    #[test]
    fn names_the_parts_as_a_record_names_them() {
        // Act
        let names: Vec<String> = canon(BASE)
            .parts
            .into_iter()
            .map(|part| part.name)
            .collect();

        // Assert
        assert_eq!(
            names,
            [
                "role:lead",
                "phases",
                "current",
                "rule:accept * #power",
                "list"
            ]
        );
    }

    #[test]
    fn flattens_sorts_and_writes_out_defaults_in_expressions() {
        // Act
        let text =
            canon("accept * { require: (role(b) and any(2)) and (holder or forbidden) }").text;

        // Assert
        assert!(
            text.contains("require: any(2) and (forbidden or holder) and role(b, 1)"),
            "{text}"
        );
    }

    #[test]
    fn writes_names_as_identifiers_where_they_fit() {
        // Act
        let text = canon("role r { \"alice\", \"carol@example.com\" }").text;

        // Assert
        assert_eq!(text, "role r { \"carol@example.com\", alice }\n");
    }

    #[test]
    fn leaves_out_the_file_comment() {
        // Act
        let text = canon("// The file.\n\nrole r { a }\n").text;

        // Assert
        assert_eq!(text, "role r { a }\n");
    }

    #[test]
    fn reading_the_canonical_form_again_gives_the_same_form() {
        // Arrange
        let input = "\
// A file.

// Leads.
role lead for #power { bob, // the second
  alice }
accept structure * #power except b_node, a_node held #x when phase >= cdr {
    // Why.
    require: holder or (any(2) and role(lead)) or including(id(github:1))
    only:
        // At CDR.
        fresh(cdr), frontend(serve, browser)
}
";

        // Act
        let first = canon(input);
        let second = canon(&first.text);

        // Assert
        assert_eq!(first.text, second.text);
        assert_eq!(first.parts, second.parts);
    }

    #[test]
    fn eval_clean_is_printed_as_written_and_sorted_among_the_operands() {
        // Arrange
        let input = "\
accept policy current {
    require: role(chief) and eval-clean
}
";

        // Act
        let printed = print::policy(&parse_clean(input).policy, true);
        let first = canon(input);
        let second = canon(&first.text);

        // Assert: the printer keeps the order written, and the canonical
        // form sorts the operands by their text and reads back as itself.
        assert_eq!(printed, input);
        assert!(
            first
                .text
                .contains("require: eval-clean and role(chief, 1)"),
            "{}",
            first.text
        );
        assert_eq!(first.text, second.text);
        assert_eq!(first.parts, second.parts);
    }

    #[test]
    fn the_printer_keeps_the_order_and_nesting_written() {
        // Arrange
        let input = "\
role lead { bob, alice }

accept * {
    require: (holder and any(1)) and role(lead)
}
";

        // Act
        let printed = print::policy(&parse_clean(input).policy, true);

        // Assert
        assert_eq!(printed, input);
    }

    #[test]
    fn breaks_a_long_requirement_before_or_and_then_before_and() {
        // Arrange
        let long = "role(a_very_long_role_name_for_the_power_subsystem_leads, 1) and role(another_long_role_name_for_the_thermal_subsystem_leads, 1)";
        let input = format!("accept * {{ require: {long} and any(2) or holder or forbidden }}");

        // Act
        let printed = print::policy(&parse_clean(&input).policy, false);

        // Assert
        assert_eq!(
            printed,
            "accept * {
    require: role(a_very_long_role_name_for_the_power_subsystem_leads, 1)
            and role(another_long_role_name_for_the_thermal_subsystem_leads, 1)
            and any(2)
        or holder
        or forbidden
}
"
        );
        assert_eq!(print::policy(&parse_clean(&printed).policy, false), printed);
    }

    #[test]
    fn swapping_equal_rules_or_entries_with_different_comments_changes_nothing() {
        // Arrange
        let first = "\
// One.
accept * { require: any(1) }
// Two.
accept * { require: any(1) }
role r {
    // First.
    alice,
    // Second.
    alice
}
";
        let swapped = "\
// Two.
accept * { require: any(1) }
// One.
accept * { require: any(1) }
role r {
    // Second.
    alice,
    // First.
    alice
}
";

        // Act & Assert
        assert_eq!(canon(first).version, canon(swapped).version);
    }

    #[test]
    fn sorts_the_tags_of_a_rule_on_the_policy() {
        // Act & Assert
        assert_eq!(
            canon("accept policy rule * #z #a { require: any(1) }").version,
            canon("accept policy rule * #a #z { require: any(1) }").version
        );
    }

    #[test]
    fn sorts_the_patterns_of_except_by_their_text_as_written() {
        // Arrange: `*` sorts before every id, and a namespace by its text
        // with `::*`, so after the ids its text starts with.
        let written = "accept * except power::heritage::*, power::bus, power::*, cell, * \
                       { require: any(1) }";

        // Act
        let canonical = canon(written);

        // Assert
        assert_eq!(
            canonical.parts[0].name,
            "rule:accept * except *, cell, power::*, power::bus, power::heritage::*"
        );
        assert_eq!(
            canonical.version,
            canon(
                "accept * except *, cell, power::*, power::bus, power::heritage::* \
                 { require: any(1) }"
            )
            .version
        );
    }

    #[test]
    fn a_namespace_and_the_id_it_is_written_from_are_different_rules() {
        // Act & Assert
        assert_ne!(
            canon("accept power::* { require: any(1) }").version,
            canon("accept power { require: any(1) }").version
        );
    }

    #[test]
    fn prints_every_part_selector_and_reads_it_back() {
        // Arrange
        let input = "\
accept policy {
    require: any(1)
}

accept policy role * {
    require: any(1)
}

accept policy role lead {
    require: any(1)
}

accept policy phases {
    require: any(1)
}

accept policy current {
    require: any(1)
}

accept policy list {
    require: any(1)
}

accept policy rule {
    require: any(1)
}

accept policy rule heritage_bus #power #eps {
    require: any(1)
}

accept policy rule power::heritage::* #power {
    require: any(1)
}

resolved bind power::* #eps except power::heritage::*, power::bus {
    require: any(1)
}
";

        // Act
        let printed = print::policy(&parse_clean(input).policy, false);

        // Assert
        assert_eq!(printed, input);
        assert_eq!(print::policy(&parse_clean(&printed).policy, false), printed);
    }
}

/// The errors [`super::phases`] finds in `input`, as the text each covers
/// and the message.
fn phase_errors(input: &str) -> Vec<(String, String)> {
    let parse = parse_clean(input);
    let errors = super::phases(&parse.policy).expect_err("the phases are refused");
    errors
        .into_iter()
        .map(|error| {
            let span = error.span.expect("anchored");
            (input[span.start..span.end].to_owned(), error.message)
        })
        .collect()
}

#[test]
fn the_phases_of_a_policy_are_its_phases_and_current() {
    let parse = parse_clean("phases { design, test }\ncurrent test\n");
    let phases = super::phases(&parse.policy).expect("the phases are read");
    assert_eq!(phases.order, ["design", "test"]);
    assert_eq!(phases.current, "test");
    let none = super::phases(&parse_clean("role chief { alice }\n").policy).expect("none");
    assert!(none.is_empty());
}

#[test]
fn phases_or_current_declared_twice_is_an_error_at_the_second() {
    let errors = phase_errors("phases { a }\ncurrent a\nphases { b }\ncurrent a\n");
    assert_eq!(
        errors,
        [
            (
                "phases { b }".to_owned(),
                "`phases` is declared more than once".to_owned()
            ),
            (
                "current a".to_owned(),
                "`current` is declared more than once".to_owned()
            ),
        ]
    );
}

#[test]
fn phases_without_current_and_the_reverse_are_errors() {
    assert_eq!(
        phase_errors("phases { a, b }\n"),
        [(
            "phases { a, b }".to_owned(),
            "`phases` is declared without `current`".to_owned()
        )]
    );
    assert_eq!(
        phase_errors("current a\n"),
        [(
            "a".to_owned(),
            "`current` is declared without `phases`".to_owned()
        )]
    );
}
