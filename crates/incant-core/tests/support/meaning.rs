//! What formatting must not change, read without the formatter: a text brought to a form in which only blanks that mean
//! nothing are gone. Two texts with the same form mean the same.

pub fn meaning(language: &str, text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    match language {
        "JSON" => json(&text),
        "XML" => xml(&text),
        _ => css(&text, language == "SCSS"),
    }
}

/// The end of a string or comment that starts at the beginning of `rest`, or 0.
fn whole(rest: &str, slashes: bool, single: bool) -> usize {
    if let Some(body) = rest.strip_prefix("/*") {
        return body.find("*/").map_or(rest.len(), |at| at + 4);
    }
    if slashes && rest.starts_with("//") {
        return rest.find('\n').unwrap_or(rest.len());
    }
    let quote = rest.as_bytes()[0];
    if quote != b'"' && !(single && quote == b'\'') {
        return 0;
    }
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote as char => return i + 1,
            _ => {}
        }
    }
    rest.len()
}

fn json(text: &str) -> Vec<String> {
    let (mut out, mut at, mut joins) = (Vec::<String>::new(), 0, false);
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap();
        let end = whole(rest, true, false);
        if end > 0 {
            out.push(rest[..end].to_owned());
            (at, joins) = (at + end, false);
        } else if c.is_whitespace() || "{}[],:".contains(c) {
            if !c.is_whitespace() {
                out.push(c.to_string());
            }
            (at, joins) = (at + 1, false);
        } else {
            if joins {
                out.last_mut().unwrap().push(c)
            } else {
                out.push(c.to_string())
            }
            (at, joins) = (at + c.len_utf8(), true);
        }
    }
    out
}

fn squeezed(text: &str) -> String {
    text.split([' ', '\n', '\t', '\r']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Tags with one blank between attributes, and all text, but for blanks between elements that hold only elements.
fn xml(text: &str) -> Vec<String> {
    // Each part with the depth it stands at.
    let (mut parts, mut at, mut depth) = (Vec::<(usize, String)>::new(), 0, 0);
    while at < text.len() {
        let rest = &text[at..];
        let until = |mark: &str| rest.find(mark).map_or(rest.len(), |i| i + mark.len());
        let (end, form) = if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            (end, rest[..end].to_owned())
        } else if rest.starts_with("<!--") {
            (until("-->"), rest[..until("-->")].to_owned())
        } else if rest.starts_with("<![CDATA[") {
            (until("]]>"), rest[..until("]]>")].to_owned())
        } else if rest.starts_with("<?") {
            (until("?>"), rest[..until("?>")].to_owned())
        } else if rest.starts_with("<!") {
            let end = if rest[..until(">")].contains('[') { until("]>") } else { until(">") };
            (end, rest[..end].to_owned())
        } else {
            let (mut end, mut form) = (0, String::new());
            loop {
                let next = rest[end..].find(['"', '\'', '>']).map_or(rest.len(), |i| end + i);
                let outside = squeezed(&rest[end..next]).replace("= ", "=").replace(" =", "=");
                form = format!("{form}{}{outside}", if form.is_empty() || outside.is_empty() { "" } else { " " });
                if next == rest.len() || rest[next..].starts_with('>') {
                    break (next + 1, form.replace("\" /", "\"/").replace("' /", "'/") + ">");
                }
                let close = next + 2 + rest[next + 1..].find(&rest[next..=next]).unwrap_or(rest.len() - next - 2);
                form.push_str(&rest[next..close]);
                end = close;
            }
        };
        if form.starts_with("</") {
            depth -= 1;
        }
        parts.push((depth, form.clone()));
        let opens = form.starts_with('<') && !form.starts_with("<!") && !form.starts_with("<?");
        depth += usize::from(opens && !form.starts_with("</") && !form.ends_with("/>"));
        at += end;
    }
    let blank = |s: &str| s.trim_matches([' ', '\n', '\t', '\r']).is_empty();
    // For each depth: the content of the open element there counts.
    let (mut kept, mut out) = (vec![false], Vec::new());
    for (i, (depth, form)) in parts.iter().enumerate() {
        if form.starts_with("</") {
            kept.pop();
        }
        if !blank(form) || kept[kept.len() - 1] {
            out.push(form.clone());
        }
        if parts.get(i + 1).is_some_and(|next| next.0 > *depth) || (form.starts_with('<') && opens(form)) {
            let inside = parts[i + 1..].iter().take_while(|p| p.0 > *depth).filter(|p| p.0 == depth + 1);
            let texts = inside.clone().any(|p| (!p.1.starts_with('<') && !blank(&p.1)) || p.1.starts_with("<![CDATA["));
            let elements = inside.clone().any(|p| opens(&p.1) || p.1.ends_with("/>"));
            let asks =
                form.contains("xml:space=\"preserve\"") || form.starts_with("<pre>") || form.starts_with("<pre ");
            kept.push(kept[kept.len() - 1] || texts || !elements || asks);
        }
    }
    out
}

fn opens(form: &str) -> bool {
    form.starts_with('<') && !["</", "<!", "<?"].iter().any(|s| form.starts_with(s)) && !form.ends_with("/>")
}

/// Statements with one blank for each run, and none where it means nothing.
fn css(text: &str, slashes: bool) -> Vec<String> {
    let (mut out, mut at) = (Vec::new(), 0);
    // The parts of the statement: a string, a comment or a character, and whether brackets are open around it.
    let mut parts: Vec<(String, usize)> = Vec::new();
    let mut depth = 0;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap();
        let custom = parts.len() > 2 && parts[0].0 == "-" && parts[1].0 == "-" && parts.iter().any(|p| p.0 == ":");
        let address = rest.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("url("))
            && !rest[4..].trim_start().starts_with(['"', '\''])
            && !parts.last().is_some_and(|p| p.0.chars().all(|c| c.is_alphanumeric() || c == '-'));
        let mut end = whole(rest, slashes && !custom, true);
        if address || rest.starts_with("#{") || rest.starts_with("@{") {
            let (open, close) = if address { ('(', ')') } else { ('{', '}') };
            let mut nested = 0;
            for (i, c) in rest.char_indices() {
                nested += i32::from(c == open) - i32::from(c == close);
                if c == close && nested == 0 {
                    end = i + 1;
                    break;
                }
            }
        }
        if end == 0 && rest.starts_with('\\') {
            end = 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
        }
        if end > 0 {
            parts.push((rest[..end].to_owned(), depth));
            at += end;
            continue;
        }
        at += c.len_utf8();
        depth = if ")]".contains(c) || (custom && c == '}' && depth > 0) { depth.saturating_sub(1) } else { depth };
        if depth == 0 && (";}".contains(c) || (c == '{' && !custom)) {
            out.extend(statement(&parts, c));
            out.push(c.to_string());
            parts.clear();
            continue;
        }
        if c.is_whitespace() {
            if custom || parts.last().is_some_and(|p| p.0 != " ") {
                parts.push((" ".to_owned(), depth));
            }
        } else {
            parts.push((c.to_string(), depth));
        }
        depth += usize::from("([".contains(c) || (custom && c == '{'));
    }
    out.extend(statement(&parts, '}'));
    out
}

fn statement(parts: &[(String, usize)], end: char) -> Vec<String> {
    let is = |i: usize, set: &str| parts.get(i).is_some_and(|p| p.0.len() == 1 && set.contains(&p.0));
    let comment = |i: usize| parts.get(i).is_some_and(|p| p.0.starts_with("/*") || p.0.starts_with("//"));
    let colon = (0..parts.len()).find(|&i| is(i, ":")).filter(|_| end != '{' && !is(0, "@.&"));
    if is(0, "-") && is(1, "-") {
        return vec![parts.iter().map(|p| p.0.as_str()).collect::<String>().trim_end().to_owned()];
    }
    // Comments between statements stand apart.
    let selector = end == '{' && !is((0..parts.len()).find(|&i| !comment(i) && !is(i, " ")).unwrap_or(0), "@");
    let mut out = String::new();
    let mut started = false;
    for (i, part) in parts.iter().enumerate() {
        if part.0 == " " {
            let near = |set: &str| (i > 0 && is(i - 1, set)) || is(i + 1, set);
            let combines = selector && part.1 == 0 && near(">+~");
            let edge = i == 0 || i + 1 == parts.len() || (!started && comment(i - 1));
            let inner = is(i - usize::from(i > 0), "([") || is(i + 1, ")]") || near(",");
            if edge || combines || inner || colon.is_some_and(|c| i + 1 == c || i == c + 1) {
                continue;
            }
        }
        started |= part.0 != " " && !comment(i);
        out.push_str(&part.0);
    }
    if out.is_empty() { Vec::new() } else { vec![out] }
}
