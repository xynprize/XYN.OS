use xyn_script::{Argument, Expr, ExprKind, Literal, Span, StatementKind, parse};

fn shape(expr: &Expr<'_>) -> String {
    match &expr.kind {
        ExprKind::Identifier(name) => name.to_string(),
        ExprKind::Literal(Literal::Number(n)) => n.to_string(),
        ExprKind::Literal(Literal::String(value)) => format!("{value:?}"),
        ExprKind::Literal(Literal::UnitNumber(n, unit)) => format!("{n}{unit:?}"),
        ExprKind::Literal(literal) => format!("{literal:?}"),
        ExprKind::Group(inner) => format!("({})", shape(inner)),
        ExprKind::List(items) => format!(
            "[{}]",
            items.iter().map(shape).collect::<Vec<_>>().join(",")
        ),
        ExprKind::Unary { op, value } => format!("({op:?} {})", shape(value)),
        ExprKind::Binary { left, op, right } => {
            format!("({op:?} {} {})", shape(left), shape(right))
        }
        ExprKind::Member { object, name } => format!("{}.{name}", shape(object)),
        ExprKind::Index { object, index } => format!("{}[{}]", shape(object), shape(index)),
        ExprKind::Call { callee, args } => format!(
            "{}({})",
            shape(callee),
            args.iter()
                .map(|Argument { name, value, .. }| {
                    let value = shape(value);
                    name.map_or_else(|| value.clone(), |name| format!("{name}={value}"))
                })
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn shapes(source: &str) -> Vec<String> {
    parse(source)
        .unwrap()
        .statements
        .iter()
        .map(|statement| match &statement.kind {
            StatementKind::Let { name, value } => format!("let {name}={}", shape(value)),
            StatementKind::Assign { target, op, value } => {
                format!("{:?} {} {}", op, shape(target), shape(value))
            }
            StatementKind::Expr(expr) => shape(expr),
            StatementKind::Notes { .. } => panic!("unexpected note statement in this fixture"),
            StatementKind::Quick {
                command,
                receiver,
                argument,
            } => format!(
                "quick {}{command} {}",
                receiver.map_or(String::new(), |name| format!("{name} ")),
                shape(argument)
            ),
        })
        .collect()
}

#[test]
fn golden_documented_examples() {
    let source = r#"channel2 = sample("kick.wav").insert(eggplant)
channel2.route(mixer[8])
mixer[8].fx.add(coconut)
mixer[8].fx.remove(coconut)
channel2.fx[8].replace(eggplant) # slot must exist
channel2.compress(threshold=-24db, ratio=5:1, mix=100%)
channel3 = channel2
channel4 = channel2.except(coconut)
channel5 = link(channel2)
selected.fx.add(eggplant)
lead.fx.find(eggplant).band(3).gain = -4db
lead.fx.find(coconut).threshold = -24db
tracks.filter(name="Vocal*").compress(ratio=3:1)
tracks.sort(by=name)
melody.notes.transpose(7st)
schedule(scene2.launch, at=next.bar)
let ref = channel2
clone(channel2)
plugin("Eggplant EQ")
channel2.fx.find(eggplant)
ch2 vol -6
ch2 add egg
ch2 rm coco
bpm 140
recall 30s
help selected
"#;
    assert_eq!(
        shapes(source),
        [
            "Set channel2 sample(\"kick.wav\").insert(eggplant)",
            "channel2.route(mixer[8])",
            "mixer[8].fx.add(coconut)",
            "mixer[8].fx.remove(coconut)",
            "channel2.fx[8].replace(eggplant)",
            "channel2.compress(threshold=(Negate 24Decibels),ratio=Ratio { numerator: 5.0, denominator: 1.0 },mix=100Percent)",
            "Set channel3 channel2",
            "Set channel4 channel2.except(coconut)",
            "Set channel5 link(channel2)",
            "selected.fx.add(eggplant)",
            "Set lead.fx.find(eggplant).band(3).gain (Negate 4Decibels)",
            "Set lead.fx.find(coconut).threshold (Negate 24Decibels)",
            "tracks.filter(name=\"Vocal*\").compress(ratio=Ratio { numerator: 3.0, denominator: 1.0 })",
            "tracks.sort(by=name)",
            "melody.notes.transpose(7Semitones)",
            "schedule(scene2.launch,at=next.bar)",
            "let ref=channel2",
            "clone(channel2)",
            "plugin(\"Eggplant EQ\")",
            "channel2.fx.find(eggplant)",
            "quick ch2 vol (Negate 6)",
            "quick ch2 add egg",
            "quick ch2 rm coco",
            "quick bpm 140",
            "quick recall 30Seconds",
            "quick help selected",
        ]
    );
}

#[test]
fn golden_arithmetic_multiline_and_contextual_durations() {
    assert_eq!(
        shapes(
            "let x = -2 +\n 3 * 4; x += 1 / 2/3\nfoo\n .bar([1, 2], length=1/16, duration=1 / 16)"
        ),
        [
            "let x=(Add (Negate 2) (Multiply 3 4))",
            "Add x (Divide (Divide 1 2) 3)",
            "foo.bar([1,2],length=Duration { numerator: 1, denominator: 16 },duration=(Divide 1 16))",
        ]
    );
    let source = "音(\n  length=1/16)\n";
    let program = parse(source).unwrap();
    assert_eq!(
        program.span,
        Span {
            start: 0,
            end: source.len()
        }
    );
    let StatementKind::Expr(expr) = &program.statements[0].kind else {
        panic!("expected expression");
    };
    let ExprKind::Call { args, .. } = &expr.kind else {
        panic!("expected call");
    };
    let range = |span: Span| &source[span.start..span.end];
    assert_eq!(range(program.statements[0].span), "音(\n  length=1/16)");
    assert_eq!(range(args[0].span), "length=1/16");
    assert_eq!(range(args[0].value.span), "1/16");
}

#[test]
fn positioned_syntax_and_p1_errors() {
    for (source, span, message) in [
        (
            "for x in xs",
            Span { start: 0, end: 3 },
            "not supported in v1",
        ),
        ("if true", Span { start: 0, end: 2 }, "not supported in v1"),
        ("fn f()", Span { start: 0, end: 2 }, "not supported in v1"),
        ("音[", Span { start: 4, end: 4 }, "expected an expression"),
        ("f(a=1,a=2)", Span { start: 6, end: 7 }, "duplicate named"),
        (
            "1 = x",
            Span { start: 0, end: 1 },
            "invalid assignment target",
        ),
        ("a b", Span { start: 2, end: 3 }, "expected a newline"),
    ] {
        let error = parse(source).unwrap_err();
        assert_eq!(error.span, span, "{source}");
        assert!(error.message.contains(message), "{error}");
    }
    assert!(
        parse(&"(".repeat(40))
            .unwrap_err()
            .message
            .contains("nesting")
    );
}

#[test]
fn nested_call_has_its_own_duration_context() {
    assert_eq!(
        shapes("outer(duration=inner(scale=1/16))"),
        ["outer(duration=inner(scale=(Divide 1 16)))"]
    );
}
