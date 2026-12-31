use std::collections::HashMap;
use std::time::Duration;

use attn_foundation::protocol::parse_duration;
use attn_protocol::{
    AskChoice, AskDefault, AskNumberSpec, AskQuestion, AskQuestionKind, AskWhen, AskWhenOp,
};
use attn_rt::gojson::{positional, scientific};
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;

use super::{Block, Fence, LineError, is_directive, stray_directive};

pub const MAX_CHOICES: usize = 20;

/// The kind, whether it takes whole numbers only, and the key.
pub fn parse_question_opener(opener: &str) -> Option<(AskQuestionKind, bool, &str)> {
    let (head, tail) = split_first_space(opener);
    let kind = match head {
        ":::question" => AskQuestionKind::One,
        ":::question-multi" => AskQuestionKind::Any,
        ":::question-text" => AskQuestionKind::Text,
        ":::question-file" => AskQuestionKind::File,
        ":::question-int" | ":::question-number" => AskQuestionKind::Number,
        _ => return None,
    };
    Some((kind, head == ":::question-int", tail.trim()))
}

fn split_first_space(text: &str) -> (&str, &str) {
    text.split_once([' ', '\t']).unwrap_or((text, ""))
}

pub fn valid_question_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

pub fn parse_number(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if !is_number(trimmed) {
        return None;
    }
    let value: f64 = trimmed.parse().ok()?;
    value.is_finite().then_some(value + 0.0)
}

fn is_number(text: &str) -> bool {
    let unsigned = |text: &str| text.strip_prefix(['+', '-']).unwrap_or(text).to_owned();
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let text = unsigned(text);
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(unsigned(exponent))),
        None => (text.as_str(), None),
    };
    let mantissa = match mantissa.split_once('.') {
        Some((whole, part)) => (whole.is_empty() || digits(whole)) && digits(part),
        None => digits(mantissa),
    };
    mantissa && exponent.is_none_or(|exponent| digits(&exponent))
}

pub fn is_whole(value: f64) -> bool {
    value.trunc() == value
}

pub fn format_number(value: f64) -> String {
    let value = value + 0.0;
    if value.abs() < 1e15 && (value == 0.0 || value.abs() >= 1e-6) {
        return positional(value);
    }
    let text = scientific(value);
    let Some((digits, exponent)) = text.split_once('e') else {
        return text;
    };
    match exponent.strip_prefix('-') {
        Some(exponent) => format!("{digits}e-{exponent:0>2}"),
        None => format!("{digits}e+{exponent:0>2}"),
    }
}

pub fn validate_number_answer(spec: Option<&AskNumberSpec>, raw: &str) -> Result<f64, String> {
    let integer = spec.is_some_and(|spec| spec.integer == Some(true));
    let wanted = if integer {
        "a whole number"
    } else {
        "a number"
    };
    let value =
        parse_number(raw).ok_or_else(|| format!("expects {wanted}, got {}", quote(raw.trim())))?;
    let shown = format_number(value);
    if integer && !is_whole(value) {
        return Err(format!("expects a whole number, got {shown}"));
    }
    let (min, max) = spec.map_or((None, None), |spec| (spec.min, spec.max));
    let (below, above) = (
        min.is_some_and(|min| value < min),
        max.is_some_and(|max| value > max),
    );
    match (min.map(format_number), max.map(format_number)) {
        (Some(min), Some(max)) if below || above => {
            Err(format!("must be between {min} and {max}, got {shown}"))
        }
        (Some(min), _) if below => Err(format!("must be at least {min}, got {shown}")),
        (_, Some(max)) if above => Err(format!("must be at most {max}, got {shown}")),
        _ => Ok(value),
    }
}

#[derive(Clone, Debug, Default)]
pub struct EarlierQuestion {
    pub line: usize,
    pub question: AskQuestion,
}

#[derive(Clone, Debug, Default)]
pub struct QuestionRules {
    pub strict: bool,
    pub earlier_default_line: Option<usize>,
    pub validate_when: bool,
    pub self_key: String,
    pub earlier: Vec<EarlierQuestion>,
    pub later_keys: HashMap<String, usize>,
}

struct Directive {
    value: String,
    line: usize,
    offset: usize,
}

/// The question that the block asks, and how long its default waits.
pub fn question(
    part: &Block,
    rules: &QuestionRules,
) -> Result<(AskQuestion, Option<Duration>), LineError> {
    let (first_line, strict) = (part.line + 1, rules.strict);
    let (kind, integer, _) = parse_question_opener(&part.opener).unwrap_or_default();
    let (opener_head, _) = split_first_space(&part.opener);
    let mut question = AskQuestion {
        kind,
        ..AskQuestion::default()
    };

    let mut in_context = vec![false; part.lines.len()];
    let (mut recommended, mut fallback, mut min, mut max) = (None, None, None, None);
    let mut when_lines = Vec::new();
    let mut fence = Fence::default();

    for (offset, body_line) in part.lines.iter().enumerate() {
        let trimmed = body_line.trim();
        let line = first_line + offset;
        if fence.is_open() {
            fence.track(body_line);
            in_context[offset] = true;
            continue;
        }
        if is_directive(trimmed) {
            return Err(stray_directive(trimmed, line));
        }
        let choice = parse_choice(trimmed);
        let directive = |prefix: &str| {
            trimmed.strip_prefix(prefix).map(|value| Directive {
                value: value.trim().to_owned(),
                line,
                offset,
            })
        };
        let recommendation = directive("Recommended:");
        let defaulted = directive("Default:");
        let when = directive("When:");
        let (lower, upper) = (directive("Min:"), directive("Max:"));
        if question.prompt.is_empty() {
            let of_strict =
                defaulted.is_some() || when.is_some() || lower.is_some() || upper.is_some();
            if choice.is_some() || recommendation.is_some() || (strict && of_strict) {
                break;
            }
            question.prompt = trimmed.to_owned();
            continue;
        }
        if let Some(choice) = choice {
            if question.choices.len() == MAX_CHOICES {
                let message = format!("a question offers at most {MAX_CHOICES} choices");
                return Err(LineError::new(line, message));
            }
            let same = |old: &AskChoice| equal_fold(&old.label, &choice.label);
            if question.choices.iter().any(same) {
                let message = format!("choice {} appears twice", quote(&choice.label));
                return Err(LineError::new(line, message));
            }
            question.choices.push(choice);
            continue;
        }
        if let Some(recommendation) = recommendation {
            let taken = |old: &Directive| !old.value.is_empty();
            if recommended.as_ref().is_some_and(taken) {
                let message = "a question takes one Recommended: line";
                return Err(LineError::new(line, message));
            }
            recommended = Some(recommendation);
            continue;
        }
        if let Some(when) = when.filter(|_| defaulted.is_none()) {
            when_lines.push(when);
            continue;
        }
        let once = [
            ("Default:", defaulted, &mut fallback),
            ("Min:", lower, &mut min),
            ("Max:", upper, &mut max),
        ];
        let found = once
            .into_iter()
            .find_map(|(name, found, kept)| Some((name, found?, kept)));
        let Some((name, found, kept)) = found else {
            fence.track(body_line);
            in_context[offset] = true;
            continue;
        };
        if kept.is_none() {
            *kept = Some(found);
        } else if strict {
            let message = format!("a question takes one {name} line");
            return Err(LineError::new(line, message));
        } else {
            in_context[offset] = true;
        }
    }

    let refuse = |message: String| Err(LineError::new(first_line - 1, message));
    let recommended = recommended.filter(|line| !line.value.is_empty());
    if question.prompt.is_empty() {
        return refuse("question block has no question".to_owned());
    }
    let no_choices = question.choices.is_empty();
    if question.kind == AskQuestionKind::One && no_choices {
        question.kind = AskQuestionKind::Text;
    }
    match question.kind {
        AskQuestionKind::Text if !no_choices => {
            return refuse(":::question-text takes no choices".to_owned());
        }
        AskQuestionKind::File if strict && !no_choices => {
            return refuse(":::question-file takes no choices".to_owned());
        }
        AskQuestionKind::File if strict && recommended.is_some() => {
            return refuse(":::question-file takes no Recommended:".to_owned());
        }
        AskQuestionKind::Number if !no_choices => {
            return refuse(format!("{opener_head} takes no choices"));
        }
        AskQuestionKind::Any if no_choices => {
            return refuse(":::question-multi needs choices".to_owned());
        }
        _ => {}
    }

    parse_number_bounds(&mut question, integer, min, max, strict, &mut in_context)?;
    parse_when_lines(&mut question, when_lines, rules, &mut in_context)?;

    if let Some(recommended) = recommended {
        match question.kind {
            AskQuestionKind::Text => question.recommended = Some(recommended.value),
            AskQuestionKind::Number => {
                match validate_number_answer(question.number.as_ref(), &recommended.value) {
                    Ok(value) => question.recommended = Some(format_number(value)),
                    Err(err) if strict => {
                        let message = format!("Recommended: {err}");
                        return Err(LineError::new(recommended.line, message));
                    }
                    Err(_) => in_context[recommended.offset] = true,
                }
            }
            _ => {
                let Some(label) = choice_label(&question.choices, &recommended.value) else {
                    let named = quote(&recommended.value);
                    return refuse(format!(
                        "Recommended: names one choice, and {named} is none of them"
                    ));
                };
                question.recommended = Some(label.to_owned());
            }
        }
    }

    let mut after = None;
    if let Some(fallback) = fallback {
        match parse_fallback(&question, &fallback, rules, first_line) {
            Ok((choice, waits)) => {
                question.default = Some(choice);
                after = Some(waits);
            }
            Err(err) if strict => return Err(err),
            Err(_) => in_context[fallback.offset] = true,
        }
    }

    let context: Vec<&str> = part
        .lines
        .iter()
        .zip(in_context)
        .filter_map(|(line, keep)| keep.then_some(line.as_str()))
        .collect();
    let context = context.join("\n");
    if !context.trim().is_empty() {
        question.context = Some(context.trim_matches('\n').to_owned());
    }
    Ok((question, after))
}

fn parse_fallback(
    question: &AskQuestion,
    fallback: &Directive,
    rules: &QuestionRules,
    first_line: usize,
) -> Result<(AskDefault, Duration), LineError> {
    if question.when.is_some() {
        let message = "Default: cannot be used on a conditional question (with When:)";
        return Err(LineError::new(fallback.line, message));
    }
    let parsed = parse_default(question, &fallback.value)
        .map_err(|message| LineError::new(fallback.line, message))?;
    if let Some(line) = rules.earlier_default_line {
        let message =
            format!("an ask takes one Default:, and the question on line {line} already has one");
        return Err(LineError::new(first_line - 1, message));
    }
    Ok(parsed)
}

fn parse_number_bounds(
    question: &mut AskQuestion,
    integer: bool,
    min_line: Option<Directive>,
    max_line: Option<Directive>,
    strict: bool,
    in_context: &mut [bool],
) -> Result<(), LineError> {
    let mut bounds = [None, None];
    for ((name, directive), bound) in [("Min:", &min_line), ("Max:", &max_line)]
        .into_iter()
        .zip(&mut bounds)
    {
        let Some(directive) = directive else {
            continue;
        };
        let parsed = if question.kind == AskQuestionKind::Number {
            parse_bound(name, &directive.value, integer)
        } else {
            Err(format!(
                "{name} goes in a :::question-int or :::question-number block"
            ))
        };
        match parsed {
            Ok(value) => *bound = Some(value),
            Err(message) if strict => return Err(LineError::new(directive.line, message)),
            Err(_) => in_context[directive.offset] = true,
        }
    }
    let [mut min, mut max] = bounds;
    if let (Some(low), Some(high), Some(min_line), Some(max_line)) = (min, max, min_line, max_line)
        && low > high
    {
        if strict {
            let (low, high) = (format_number(low), format_number(high));
            let message = format!("Min: ({low}) cannot exceed Max: ({high})");
            return Err(LineError::new(min_line.line.max(max_line.line), message));
        }
        in_context[min_line.offset] = true;
        in_context[max_line.offset] = true;
        (min, max) = (None, None);
    }
    let whole = question.kind == AskQuestionKind::Number && integer;
    if whole || min.is_some() || max.is_some() {
        question.number = Some(AskNumberSpec {
            integer: whole.then_some(true),
            min,
            max,
        });
    }
    Ok(())
}

fn parse_bound(name: &str, value: &str, integer: bool) -> Result<f64, String> {
    let wanted = if integer {
        "a whole number"
    } else {
        "a number"
    };
    let number = parse_number(value)
        .ok_or_else(|| format!("{name} expects {wanted}, got {}", quote(value)))?;
    if integer && !is_whole(number) {
        let shown = format_number(number);
        return Err(format!(
            "{name} expects a whole number for :::question-int, got {shown}"
        ));
    }
    Ok(number)
}

struct AcceptedWhen {
    when: AskWhen,
    line: usize,
}

fn parse_when_lines(
    question: &mut AskQuestion,
    when_lines: Vec<Directive>,
    rules: &QuestionRules,
    in_context: &mut [bool],
) -> Result<(), LineError> {
    let mut accepted: Vec<AcceptedWhen> = Vec::new();
    for item in when_lines {
        let when = parse_when_syntax(&item.value).and_then(|when| {
            if rules.validate_when {
                validate_when_target(when, rules, &accepted)
            } else {
                Ok(when)
            }
        });
        match when {
            Ok(when) => accepted.push(AcceptedWhen {
                when,
                line: item.line,
            }),
            Err(message) if rules.strict => return Err(LineError::new(item.line, message)),
            Err(_) => in_context[item.offset] = true,
        }
    }
    if !accepted.is_empty() {
        question.when = Some(accepted.into_iter().map(|accepted| accepted.when).collect());
    }
    Ok(())
}

const WHEN_READS: &str = r#"When: reads "When: <key> = <choice>" or "When: <key> != <choice>""#;

fn parse_when_syntax(rest: &str) -> Result<AskWhen, String> {
    let at = rest
        .find([' ', '\t', '=', '!'])
        .filter(|&at| at > 0)
        .ok_or(WHEN_READS)?;
    let (key, tail) = rest.split_at(at);
    let tail = tail.trim();
    if let Some(wanted) = tail.strip_prefix("==") {
        let wanted = match wanted.trim() {
            "" => "<choice>",
            wanted => wanted,
        };
        return Err(format!(
            r#"When: uses "=" not "=="; write "When: {key} = {wanted}""#
        ));
    }
    let (op, value) = if let Some(value) = tail.strip_prefix("!=") {
        (AskWhenOp::Neq, value)
    } else if let Some(value) = tail.strip_prefix('=') {
        (AskWhenOp::Eq, value)
    } else {
        return Err(WHEN_READS.to_owned());
    };
    if !valid_question_key(key) {
        return Err(format!(
            "When: key {} must start with a lowercase letter and use only lowercase letters, digits, - or _",
            quote(key)
        ));
    }
    let value = value.trim();
    if value.is_empty() {
        let symbol = when_op_symbol(&op);
        return Err(format!(
            r#"When: needs a choice value after "{symbol}", such as "When: {key} {symbol} <choice>""#
        ));
    }
    Ok(AskWhen {
        key: key.to_owned(),
        op,
        value: value.to_owned(),
    })
}

fn validate_when_target(
    mut when: AskWhen,
    rules: &QuestionRules,
    accepted: &[AcceptedWhen],
) -> Result<AskWhen, String> {
    let key = quote(&when.key);
    if when.key == rules.self_key {
        return Err(format!(
            "When: cannot reference its own question {key}; reference an earlier choice question"
        ));
    }
    if let Some(line) = rules.later_keys.get(&when.key) {
        return Err(format!(
            "When: {key} references the question on line {line}, which comes later; move this question after it or reference an earlier choice question"
        ));
    }
    let offers_choices = |question: &AskQuestion| {
        matches!(question.kind, AskQuestionKind::One | AskQuestionKind::Any)
    };
    let earlier = rules.earlier.iter().map(|earlier| &earlier.question);
    let Some(target) = earlier.clone().rfind(|question| question.key == when.key) else {
        let choices: Vec<&str> = earlier
            .filter(|question| offers_choices(question))
            .map(|question| question.key.as_str())
            .collect();
        return Err(if choices.is_empty() {
            format!(
                "When: references unknown question {key}, and there are no earlier choice questions"
            )
        } else {
            let choices = choices.join(", ");
            format!(
                "When: references unknown question {key}; earlier choice questions are {choices}"
            )
        });
    };
    if !offers_choices(target) {
        return Err(format!(
            "When: {key} targets a {} question, and When: can only check a :::question or :::question-multi choice question",
            target.kind
        ));
    }
    let Some(label) = choice_label(&target.choices, &when.value) else {
        let valid: Vec<String> = target.choices.iter().map(|c| quote(&c.label)).collect();
        return Err(format!(
            "When: {key} has no choice {}; valid choices are {}",
            quote(&when.value),
            valid.join(", ")
        ));
    };
    when.value = label.to_owned();
    for AcceptedWhen { when: old, line } in accepted {
        if old.key != when.key {
            continue;
        }
        if old.value == when.value && old.op != when.op {
            return Err(format!(
                "When: {} contradicts When: {} on line {line}",
                shown(&when),
                shown(old)
            ));
        }
        let both_equal = old.op == AskWhenOp::Eq && when.op == AskWhenOp::Eq;
        if target.kind == AskQuestionKind::One && both_equal && old.value != when.value {
            return Err(format!(
                "When: {} contradicts When: {} on line {line} because {key} only allows one choice",
                shown(&when),
                shown(old)
            ));
        }
    }
    Ok(when)
}

fn shown(when: &AskWhen) -> String {
    format!("{} {} {}", when.key, when_op_symbol(&when.op), when.value)
}

fn when_op_symbol(op: &AskWhenOp) -> &'static str {
    if *op == AskWhenOp::Neq { "!=" } else { "=" }
}

fn parse_default(question: &AskQuestion, line: &str) -> Result<(AskDefault, Duration), String> {
    if question.kind != AskQuestionKind::One {
        return Err(
            "Default: goes in a :::question with choices, where the user picks one".to_owned(),
        );
    }
    let Some((named, wait)) = line.rsplit_once(" after ") else {
        let first = question.choices.first().map_or("", |c| c.label.as_str());
        return Err(format!(
            r#"Default: reads "Default: <choice> after <duration>", such as "Default: {first} after 2h""#
        ));
    };
    let (named, wait) = (named.trim(), wait.trim());
    let label = choice_label(&question.choices, named).ok_or_else(|| {
        format!(
            "Default: names one choice, and {} is none of them",
            quote(named)
        )
    })?;
    let nanos = parse_duration(wait).ok().filter(|&nanos| nanos > 0);
    let after = nanos.and_then(|nanos| u64::try_from(nanos).ok());
    let after = after.ok_or_else(|| {
        format!(
            "Default: waits a positive duration such as 30m, 2h or 1d, got {}",
            quote(wait)
        )
    })?;
    let choice = AskDefault {
        choice: label.to_owned(),
        ..AskDefault::default()
    };
    Ok((choice, Duration::from_nanos(after)))
}

fn parse_choice(line: &str) -> Option<AskChoice> {
    let (label, description) = cut_why(cut_checkbox(line)?);
    let (label, description) = (label.trim(), description.trim());
    (!label.is_empty()).then(|| AskChoice {
        label: label.to_owned(),
        description: (!description.is_empty()).then(|| description.to_owned()),
    })
}

fn cut_why(choice: &str) -> (&str, &str) {
    [" — ", " – ", " -- "]
        .iter()
        .find_map(|separator| choice.split_once(separator))
        .unwrap_or((choice, ""))
}

fn cut_checkbox(line: &str) -> Option<&str> {
    let rest = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))?
        .trim_start_matches(' ');
    ["[ ]", "[x]", "[X]"]
        .iter()
        .find_map(|checkbox| rest.strip_prefix(checkbox))
}

pub fn choice_label<'a>(choices: &'a [AskChoice], label: &str) -> Option<&'a str> {
    let (without_why, _) = cut_why(label);
    [label, without_why].iter().find_map(|named| {
        choices
            .iter()
            .find(|choice| equal_fold(&choice.label, named.trim()))
            .map(|choice| choice.label.as_str())
    })
}
