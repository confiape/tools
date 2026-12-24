//! JSONPath queries, as defined by RFC 9535.

mod evaluate;
mod parse;

use crate::json::{self, Node, PRETTY};
use crate::text::group;
use crate::ui::{Cell, Row, Ui};
use crate::{Error, Result, js};

pub struct Match<'a> {
    pub path: String,
    /// The value as written in the source, so numbers keep their digits.
    pub value: &'a Node,
}

/// `root` must not have duplicate keys: see [`parse_document`].
pub fn query<'a>(root: &'a Node, expression: &str) -> Result<Vec<Match<'a>>> {
    Ok(evaluate::run(root, &parse::parse(expression)?))
}

pub fn parse_document(source: &str) -> Result<Node> {
    Ok(json::without_duplicates(json::parse(source)?, &mut |_| {}))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Values,
    Paths,
    Both,
}

pub fn format(matches: &[Match], mode: Mode) -> String {
    match mode {
        Mode::Paths => matches.iter().map(|found| &*found.path).collect::<Vec<_>>().join("\n"),
        Mode::Values => json::stringify(&Node::Array(matches.iter().map(|found| found.value.clone()).collect()), PRETTY),
        Mode::Both => matches.iter().map(|found| format!("{}\n{}", found.path, json::stringify(found.value, PRETTY))).collect::<Vec<_>>().join("\n\n"),
    }
}

const EXAMPLES: [(&str, &str); 6] = [
    ("$.store.book[*].author", "el autor de cada libro"),
    ("$..price", "todos los price, a cualquier nivel"),
    ("$.store.book[-1]", "el último elemento"),
    ("$.store.book[0:2]", "los dos primeros"),
    ("$.store.book[?@.price < 10]", "los que cumplen una condición"),
    ("$.store.book[?search(@.title, '^S')].title", "los que coinciden con una expresión regular"),
];

pub fn show(ui: &mut Ui) {
    ui.default_text("query", "$");
    if let Some((example, _)) = ui.clicked_with("example:").and_then(|index| EXAMPLES.get(index.parse::<usize>().ok()?)) {
        ui.set_text("query", example);
    }
    let source = ui.text("source");
    let expression = ui.text("query");
    let mode = [Mode::Values, Mode::Paths, Mode::Both][ui.choice("mode")];
    let document = (!js::is_blank(&source)).then(|| parse_document(&source));
    let trimmed = js::trim(&expression);
    let start = expression.len() - expression.trim_start_matches(js::is_space).len();
    let matches = match &document {
        Some(Ok(root)) => Some(query(root, trimmed).map_err(|error| Error {
            message: format!("Consulta: {}", error.message),
            offset: error.offset.map(|offset| offset + start),
            ..error
        })),
        _ => None,
    };
    ui.query("query", "Consulta").invalid(matches!(matches, Some(Err(_)))).placeholder("$.store.book[*].author");
    ui.flow(|ui| {
        ui.labelled("mode", "Mostrar", &["Valores", "Rutas", "Ambos"]);
        if let Some(Ok(matches)) = &matches {
            ui.status(&match matches.len() {
                0 => "Sin coincidencias".into(),
                1 => "1 coincidencia".into(),
                count => format!("{} coincidencias", group(count as u64)),
            });
        }
    });
    match (&document, &matches) {
        (Some(Err(error)), _) => {
            ui.error(&Error { message: format!("JSON: {}", error.message), ..error.clone() }, "source");
        }
        (_, Some(Err(error))) => {
            ui.error(error, "query");
        }
        _ => {}
    }
    let output = matches.and_then(Result::ok).map(|matches| format(&matches, mode)).unwrap_or_default();
    ui.split(|ui| {
        let placeholder = r#"{"store": {"book": [{"title": "Moby Dick", "price": 8.99}]}}"#;
        ui.panel("source", "JSON").lines(16).invalid(matches!(document, Some(Err(_)))).placeholder(placeholder);
        ui.output("Resultado", output).lines(16);
    });
    if ui.details("examples", "Ejemplos de consultas (RFC 9535)") {
        let row = |(i, (example, meaning)): (usize, &(&str, &str))| {
            Row::from(vec![Cell { button: format!("example:{i}"), ..Cell::mono(*example) }, Cell::new(*meaning)])
        };
        ui.table("examples-list", &[], &[1.0, 1.0], EXAMPLES.iter().enumerate().map(row).collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::MINIFIED;
    use crate::ui::Driver;

    const STORE: &str = r#"{"store":{"book":[
  {"category":"reference","author":"Nigel Rees","title":"Sayings","price":8.95},
  {"category":"fiction","author":"Evelyn Waugh","title":"Sword","price":12.99},
  {"category":"fiction","author":"Herman Melville","title":"Moby Dick","isbn":"0-553-21311-3","price":8.99}],
  "bicycle":{"color":"red","price":399}},"odd key":1,"id":12345678901234567890}"#;

    fn run_on(document: &str, expression: &str, mode: Mode) -> String {
        let root = parse_document(document).unwrap();
        let matches = query(&root, expression).unwrap_or_else(|error| panic!("{expression}: {error}"));
        format(&matches, mode)
    }

    fn values(expression: &str) -> String {
        json::stringify(&json::parse(&run_on(STORE, expression, Mode::Values)).unwrap(), MINIFIED)
    }

    #[test]
    fn answers_the_examples_of_the_rfc() {
        for (expression, expected) in [
            ("$.store.book[*].author", r#"["Nigel Rees","Evelyn Waugh","Herman Melville"]"#),
            ("$..price", "[8.95,12.99,8.99,399]"),
            ("$..book[?@.isbn].title", r#"["Moby Dick"]"#),
            ("$..book[?@.price < 10 && @.category == 'fiction'].title", r#"["Moby Dick"]"#),
            ("$.store.book[0:2].title", r#"["Sayings","Sword"]"#),
            ("$['odd key','id']", "[1,12345678901234567890]"),
            ("$.nothing", "[]"),
            ("$..book[?length(@.title) == 5].title", r#"["Sword"]"#),
            ("$..book[?search(@.author, 'Me.v')].title", r#"["Moby Dick"]"#),
            ("$[?count(@.*) == 2].bicycle.color", r#"["red"]"#),
        ] {
            assert_eq!(values(expression), expected, "{expression}");
        }
        assert_eq!(run_on(STORE, "$..book[-1]", Mode::Paths), "$['store']['book'][2]");
    }

    /// Sections 2.3 and 2.4 of the RFC.
    #[test]
    fn follows_the_details_of_the_rfc() {
        let list = r#"["a","b","c","d","e","f","g"]"#;
        for (expression, expected) in [
            ("$[1:3]", "$[1]\n$[2]"),
            ("$[5:]", "$[5]\n$[6]"),
            ("$[1:5:2]", "$[1]\n$[3]"),
            ("$[5:1:-2]", "$[5]\n$[3]"),
            ("$[::-1]", "$[6]\n$[5]\n$[4]\n$[3]\n$[2]\n$[1]\n$[0]"),
            ("$[::0]", ""),
            ("$[0, 0]", "$[0]\n$[0]"),
            ("$[-8]", ""),
        ] {
            assert_eq!(run_on(list, expression, Mode::Paths), expected, "{expression}");
        }
        let data = r#"{"a":[3,5,1,2,4,6,{"b":"j"},{"b":"k"},{"b":{}},{"b":"kilo"}],"o":{"p":1,"q":2,"r":3,"s":5,"t":{"u":6}},"e":"f"}"#;
        for (expression, expected) in [
            ("$.a[?@.b == 'kilo']", "$['a'][9]"),
            ("$.a[?(@.b == 'kilo')]", "$['a'][9]"),
            ("$.a[?@>3.5]", "$['a'][1]\n$['a'][4]\n$['a'][5]"),
            ("$.a[?@<2 || @.b == \"k\"]", "$['a'][2]\n$['a'][7]"),
            ("$.a[?match(@.b, \"[jk]\")]", "$['a'][6]\n$['a'][7]"),
            ("$.a[?search(@.b, \"[jk]\")]", "$['a'][6]\n$['a'][7]\n$['a'][9]"),
            ("$.o[?@>1 && @<4]", "$['o']['q']\n$['o']['r']"),
            ("$.o[?@.u || @.x]", "$['o']['t']"),
            ("$.a[?@.b == $.x]", "$['a'][0]\n$['a'][1]\n$['a'][2]\n$['a'][3]\n$['a'][4]\n$['a'][5]"),
            ("$.a[?@ == @]", "$['a'][0]\n$['a'][1]\n$['a'][2]\n$['a'][3]\n$['a'][4]\n$['a'][5]\n$['a'][6]\n$['a'][7]\n$['a'][8]\n$['a'][9]"),
            ("$.a[?!@.b]", "$['a'][0]\n$['a'][1]\n$['a'][2]\n$['a'][3]\n$['a'][4]\n$['a'][5]"),
            ("$[?value(@..u) == 6]", "$['o']"),
            ("$.a[?@.b=={}]", ""),
        ] {
            if expression.ends_with("{}]") {
                assert!(query(&parse_document(data).unwrap(), expression).is_err());
            } else {
                assert_eq!(run_on(data, expression, Mode::Paths), expected, "{expression}");
            }
        }
        assert_eq!(run_on(r#"{"a'b\\\u0001\n":1}"#, "$.*", Mode::Paths), r"$['a\'b\\\u0001\n']");
        assert_eq!(run_on(r#"{"☺":{"ñ":1}}"#, r#"$["\u263A"].ñ"#, Mode::Values), "[\n  1\n]");
    }

    #[test]
    fn explains_what_is_wrong() {
        let store = parse_document(STORE).unwrap();
        for (expression, reason) in [
            ("", "empezar por «$»"),
            ("store", "empezar por «$»"),
            ("$.", "incompleta"),
            ("$[", "incompleta"),
            ("$..", "incompleta"),
            ("$.a[?@.b = 1]", "«==»"),
            ("$.a[?nope(@.b)]", "función desconocida 'nope'"),
            ("$.a[?@.* == 1]", "no admite"),
            ("$.a[?length(@.*) == 1]", "no admite"),
            ("$.a[?count(1) == 1]", "no admite"),
            ("$.a[?length(@.a)]", "no admite"),
            ("$.a[?match(@.a, 'x') == true]", "no admite"),
            ("$.a[01]", "índice"),
            ("$.a[-0]", "índice"),
            ("$.a[9007199254740992]", "índice"),
            ("$.a b", "sobra texto"),
            ("$ .a ", "sobra texto"),
            ("$.a[?'x']", "sintaxis"),
            ("$.a['\\x']", "sintaxis"),
            ("$.a[1 2]", "sintaxis"),
            ("$. a", "sintaxis"),
        ] {
            let error = query(&store, expression).err().unwrap_or_else(|| panic!("{expression} is valid"));
            assert!(error.message.contains(reason), "{expression}: {error}");
        }
        assert_eq!(query(&store, "$.store[?@.a = 1]").err().unwrap().offset, Some(13));
    }

    #[test]
    fn formats_paths_and_both() {
        assert_eq!(run_on(STORE, "$.store.bicycle.*", Mode::Paths), "$['store']['bicycle']['color']\n$['store']['bicycle']['price']");
        assert_eq!(run_on(STORE, "$.store.bicycle.*", Mode::Both), "$['store']['bicycle']['color']\n\"red\"\n\n$['store']['bicycle']['price']\n399");
    }

    #[test]
    fn uses_an_example() {
        let mut tool = Driver::new(show);
        tool.type_in("source", STORE).check("examples", true).click("example:1");
        assert_eq!(&*tool.view.find("status").unwrap().text, "4 coincidencias");
        tool.type_in("query", " $x");
        assert_eq!(tool.view.find("error").unwrap().offset, Some(2));
    }
}
