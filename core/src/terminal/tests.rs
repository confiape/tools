use super::*;

/// Runs a whole command line. The files are the contents of the sources, in order.
fn run(line: &[&str], contents: &[&[u8]]) -> Result<Outcome, String> {
    let tool = find(line[0]).unwrap_or_else(|| panic!("{}", missing(line[0])));
    match tool.parse(line[1..].iter().map(OsString::from))? {
        Command::Help => panic!("it is the help"),
        Command::Run(request) => {
            let session = tool.prepare(request)?;
            assert_eq!(session.files().count(), contents.len(), "{line:?}");
            Ok(session.finish(contents.iter().map(|content| content.to_vec()).collect()))
        }
    }
}

fn result(line: &[&str], content: &str) -> String {
    let outcome = run(line, &[content.as_bytes()]).unwrap_or_else(|error| panic!("{line:?}: {error}"));
    String::from_utf8(outcome.output.unwrap_or_else(|| panic!("{line:?}: {:?}", outcome.messages))).unwrap()
}

/// With the text in an option, so there is nothing to read.
fn typed(line: &[&str]) -> String {
    String::from_utf8(run(line, &[]).unwrap().output.unwrap()).unwrap()
}

fn failure(line: &[&str], content: &str) -> Vec<String> {
    let outcome = run(line, &[content.as_bytes()]).unwrap();
    assert_eq!(outcome.output, None, "{line:?}");
    outcome.messages
}

fn describe(tool: &Terminal) -> String {
    let mut out = format!("{}\n", tool.tool.id);
    for control in tool.controls() {
        let id = &control.id;
        out += &match &control.takes {
            Takes::Choice(values, default) => {
                let values: Vec<String> = values.iter().enumerate().map(|(at, value)| if Some(at) == *default { format!("[{value}]") } else { value.clone() }).collect();
                format!("  --{id} {}\n", values.join(" "))
            }
            Takes::Check(true) => format!("  --no-{id}\n"),
            Takes::Check(false) => format!("  --{id}\n"),
            Takes::Text { default, digits: None, .. } => format!("  --{id} TEXT {default}").trim_end().to_owned() + "\n",
            Takes::Text { digits: Some(digits), .. } => format!("  --{id} NUMBER of {digits}\n"),
        };
    }
    out
}

/// The scripts of the users have these names, and count on these defaults, in brackets. If a control changes on the
/// screen, keep the old name with `names` in the catalog. Only a new option or value is safe to add here.
#[test]
fn the_names_that_scripts_use_do_not_change() {
    let found: String = TOOLS.iter().map(describe).collect();
    let expected = include_str!("options.txt");
    assert!(found == expected, "the options are not the ones of options.txt. Now they are:\n{found}");
}

#[test]
fn every_tool_of_text_data_and_encoding_is_here_or_has_a_reason() {
    for tool in crate::registry::TOOLS.iter().filter(|tool| ["data", "text", "encoding"].contains(&tool.category)) {
        let is_left_out = LEFT_OUT.iter().any(|(id, reason)| *id == tool.id && !reason.is_empty());
        assert!(find(tool.id).is_some() != is_left_out, "{} has to be in one of the lists of catalog.rs", tool.id);
    }
    assert!(LEFT_OUT.iter().all(|(id, _)| crate::registry::find(id).is_some()));
}

#[test]
fn the_names_can_be_written_in_a_terminal() {
    let is_plain = |name: &str| !name.is_empty() && !name.starts_with('-') && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    for tool in TOOLS {
        let controls = tool.controls();
        for (at, control) in controls.iter().enumerate() {
            assert!(is_plain(&control.id) && control.id != "help" && !control.id.starts_with("no-"), "{} --{}", tool.tool.id, control.id);
            assert!(controls[..at].iter().all(|other| other.id != control.id), "{} --{}", tool.tool.id, control.id);
            if let Takes::Choice(values, _) = &control.takes {
                assert!(values.iter().enumerate().all(|(at, value)| is_plain(value) && !values[..at].contains(value)), "{} {values:?}", tool.tool.id);
            }
        }
        let (_, view) = tool.open();
        for (id, names) in tool.names {
            assert_eq!(view.find(id).unwrap().options.len(), names.len(), "{} --{id}", tool.tool.id);
        }
    }
}

/// Each value alone, with what it needs: none is refused, and the control is really there.
#[test]
fn every_option_works() {
    for tool in TOOLS {
        for control in tool.controls().iter().filter(|control| !control.is_own) {
            let settings = match &control.takes {
                Takes::Choice(values, _) => (0..values.len()).map(Setting::Choose).collect(),
                Takes::Check(_) => vec![Setting::Check(true), Setting::Check(false)],
                Takes::Text { .. } => continue,
            };
            for setting in settings {
                let mut line: Vec<OsString> = control.written(&setting).split(' ').chain(control.needs.split_whitespace()).map(OsString::from).collect();
                if let Output::Rows { option, .. } = tool.output {
                    line.push(format!("--{option}=camelcase").into());
                }
                if let Input::Each(_) = tool.input {
                    line.extend(["a".into(), "b".into()]);
                }
                let Ok(Command::Run(request)) = tool.parse(line.clone()) else { panic!("{} {line:?}", tool.tool.id) };
                if let Err(error) = tool.prepare(request) {
                    panic!("{} {line:?}: {error}", tool.tool.id);
                }
            }
        }
    }
}

#[test]
fn a_calculation_that_is_not_complete_fails() {
    assert_eq!(result(&["calculator"], "(12.5 + 3) * 2^8\n"), "3968\n");
    let rounded = run(&["calculator", "--source", "1.234/3"], &[]).unwrap();
    assert_eq!(rounded.messages.len(), 2);
    assert_eq!(rounded.output.unwrap(), b"0.411333333333333\n");
    for source in ["", "2+", "5/0"] {
        let outcome = run(&["calculator"], &[source.as_bytes()]).unwrap();
        assert_eq!((outcome.output, outcome.messages.len()), (None, 1), "{source}");
    }
}

#[test]
fn every_tool_gives_its_result() {
    for (line, content, expected) in [
        (&["json-pretty"][..], r#"{"b":1,"a":[]}"#, "{\n  \"b\": 1,\n  \"a\": []\n}\n"),
        (&["json-pretty", "--mode", "minificar", "--sort"], r#"{"b": 1, "a": 2}"#, "{\"a\":2,\"b\":1}\n"),
        (&["json-pretty", "--indent=tab"], "[1]", "[\n\t1\n]\n"),
        (&["data-convert"], r#"{"a": 1}"#, "a: 1\n"),
        (&["data-convert", "--types", "--to", "json", "--from", "xml"], "<a><b>1</b></a>", "{\n  \"a\": {\n    \"b\": 1\n  }\n}\n"),
        (&["csv-json", "--no-types"], "id\n1\n", "[\n  {\n    \"id\": \"1\"\n  }\n]\n"),
        (&["csv-json", "--write", "tabulador", "--direction", "json-a-csv"], r#"[{"a": 1, "b": 2}]"#, "a\tb\n1\t2\n"),
        (&["jsonpath", "--query", "$..a", "--mode", "rutas"], r#"{"a": 1}"#, "$['a']\n"),
        (&["yaml-validate"], "a: 1", "{\n  \"a\": 1\n}\n"),
        (&["markup-format", "--minify"], "<a>\n  <b/>\n</a>", "<a><b/></a>\n"),
        (&["markup-format", "--language", "html"], "<ul><li>a</li></ul>", "<ul>\n  <li>a</li>\n</ul>\n"),
        (&["lines"], "b10\nb9\nb9\n", "b9\nb10\n"),
        (&["lines", "--order", "inverso", "--no-dedupe"], "a\nb\nb", "b\nb\na\n"),
        (&["slug", "--separator", "guion-bajo", "--limit", "6"], "Año Nuevo", "ano\n"),
        (&["markdown-table"], "|a|b|\n|-|-|\n|1|2|", "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n"),
        (&["base64"], "a\n", "YQo=\n"),
        (&["url"], "a b", "a%20b\n"),
        (&["url", "--action", "decodificar"], "a%20b", "a b\n"),
        (&["escape", "--target", "shell"], "it's", "'it'\\''s'\n"),
        (&["escape", "--no-quotes"], "a\"b", "a\\\"b\n"),
        (&["hex-text"], "Aé", "41 c3 a9\n"),
        (&["hex-text", "--from", "hex"], "41c3a9", "Aé\n"),
        (&["hex-text", "--from", "binario", "--to", "hex"], "01000001", "41\n"),
        (&["unicode-escape", "--style", "codepoint"], "🚀", "\\u{1F680}\n"),
        (&["html-entities", "--style", "con-nombre"], "<ñ>", "&lt;&ntilde;&gt;\n"),
        (&["html-entities", "--action", "decodificar"], "&lt;", "<\n"),
        (&["base32-58", "--no-padding"], "a", "ME\n"),
        (&["base32-58", "--base", "base58", "--action", "decodificar"], "2g", "a\n"),
    ] {
        assert_eq!(result(line, content), expected, "{line:?}");
    }
    let tried = include_str!("tests.rs");
    assert!(TOOLS.iter().all(|tool| tried.contains(&format!("&[\"{}\"", tool.tool.id))));
}

#[test]
fn each_style_of_letters_is_a_value() {
    for (style, expected) in [
        ("camelcase", "holaMundo"),
        ("pascalcase", "HolaMundo"),
        ("snake-case", "hola_mundo"),
        ("constant-case", "HOLA_MUNDO"),
        ("kebab-case", "hola-mundo"),
        ("train-case", "Hola-Mundo"),
        ("dot-case", "hola.mundo"),
        ("path-case", "hola/mundo"),
        ("minusculas", "hola mundo"),
        ("mayusculas", "HOLA MUNDO"),
        ("tipo-oracion", "Hola mundo"),
        ("tipo-titulo", "Hola Mundo"),
        ("cada-palabra", "Hola Mundo"),
        ("invertir", "HOLA mUNDO"),
    ] {
        assert_eq!(result(&["text-case", "--style", style], "hola Mundo"), format!("{expected}\n"), "{style}");
    }
    assert!(run(&["text-case"], &[]).unwrap_err().starts_with("falta «--style», que puede ser: camelcase, "));
}

#[test]
fn compares_two_files_as_a_patch() {
    let compare = |line: &[&str], left: &str, right: &str| run(line, &[left.as_bytes(), right.as_bytes()]).unwrap().output.unwrap();
    let patch = compare(&["text-diff", "a.txt", "-"], "a\nb", "a\nc");
    assert_eq!(String::from_utf8(patch).unwrap(), "--- original\n+++ nuevo\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n");
    assert!(compare(&["text-diff", "a.txt", "b.txt"], "a", "a").is_empty());
    assert!(compare(&["text-diff", "--case", "a.txt", "b.txt"], "a", "A").is_empty());
    // More than what the screen shows at once.
    let many = "a\n".repeat(9000);
    assert_eq!(compare(&["text-diff", "a.txt", "b.txt"], "", &many).iter().filter(|&&byte| byte == b'+').count(), 9000 + 4);

    assert_eq!(run(&["text-diff", "a.txt"], &[]), Err("faltan archivos: son 2, y uno puede ser -, la entrada estándar".into()));
    assert_eq!(run(&["text-diff", "-", "-"], &[]), Err("la entrada estándar solo se puede leer una vez".into()));
    assert_eq!(run(&["text-diff", "a", "b", "c"], &[]), Err("sobra «c»".into()));
}

#[test]
fn base64_keeps_every_byte() {
    let image = b"\x89PNG\r\n\x1a\n\xff\x00";
    let encoded = run(&["base64", "--mode", "archivo", "--format", "data-uri", "dir/a.png"], &[image]).unwrap().output.unwrap();
    assert!(encoded.starts_with(b"data:image/png;base64,iVBOR"));
    assert_eq!(run(&["base64", "--mode", "decodificar"], &[&encoded]).unwrap().output.unwrap(), image);
    // Without an end of line that was not there.
    assert_eq!(result(&["base64", "--mode", "decodificar"], "YQ=="), "a");
    assert_eq!(run(&["base64"], &[image]).unwrap(), Outcome { output: None, messages: vec!["la entrada no es texto UTF-8".into()] });
}

#[test]
fn an_address_is_shown_in_parts() {
    let parts = result(&["url", "--action", "analizar"], "https://a.com/x?q=1%092&r");
    assert_eq!(parts, "Protocolo\thttps\nHost\ta.com\nPuerto\t443\t(por defecto)\nRuta\t/x\n\nClave\tValor\nq\t1\\t2\nr\t\n");
}

#[test]
fn the_text_can_come_in_an_option() {
    assert_eq!(typed(&["url", "--source", "a b"]), "a%20b\n");
    assert_eq!(typed(&["url", "--source=--a=b"]), "--a%3Db\n");
    assert_eq!(typed(&["base64", "--encoded", "YQ==", "--mode", "decodificar"]), "a");
    assert_eq!(typed(&["hex-text", "--hex", "41"]), "A\n");
    assert_eq!(typed(&["text-diff", "--left", "a", "--right", "a"]), "");
    assert_eq!(run(&["url", "--source", "a", "b.txt"], &[]), Err("sobra «b.txt»".into()));
    assert_eq!(run(&["hex-text", "--hex", "41", "--from", "hex"], &[]), Err("la entrada está dos veces en las opciones".into()));
}

#[test]
fn what_does_not_exist_is_an_error() {
    for (line, expected) in [
        (&["json-pretty", "--nada"][..], "no existe la opción «--nada»"),
        (&["json-pretty", "-s"], "no existe la opción «-s»"),
        (&["json-pretty", "--no-mode"], "no existe la opción «--no-mode»"),
        (&["text-diff", "--everything"], "no existe la opción «--everything»"),
        (&["json-pretty", "--mode", "otro"], "«otro» no es un valor de «--mode». Puede ser: formatear, minificar"),
        (&["json-pretty", "--mode"], "falta el valor de «--mode»"),
        (&["json-pretty", "--sort=no"], "«--sort» no lleva un valor. Existen «--sort» y «--no-sort»"),
        (&["json-pretty", "--sort", "--no-sort"], "la opción «--sort» está repetida"),
        (&["json-pretty", "a", "b"], "sobra «b»"),
        (&["slug", "--limit", "muchos"], "«muchos» no es un valor de «--limit». Es un número de hasta 4 cifras"),
        (&["slug", "--limit", "10000"], "«10000» no es un valor de «--limit». Es un número de hasta 4 cifras"),
        (&["hex-text", "--to", "texto"], "la entrada y el resultado son lo mismo: texto"),
        // They exist, but would do nothing here.
        (&["json-pretty", "--indent", "4", "--mode", "minificar"], "«--indent» no sirve con las demás opciones"),
        (&["lines", "--descending", "--order", "ninguno"], "«--descending» no sirve con las demás opciones"),
        (&["escape", "--dialect", "mysql"], "«--dialect» no sirve con las demás opciones. Necesita «--target sql»"),
    ] {
        assert_eq!(run(line, &[]), Err(expected.into()), "{line:?}");
    }
    assert_eq!(missing("nada"), "no existe la herramienta «nada». «tools list» muestra las que hay");
    assert!(missing("markdown").starts_with("«markdown» solo está en la ventana: "));
    assert_eq!(missing("ping"), "«ping» todavía no se puede usar desde la terminal, solo en la ventana");
}

#[test]
fn a_failure_gives_its_reason_and_no_result() {
    assert!(failure(&["json-pretty"], "{\n  \"a\": }")[0].starts_with("Línea 2, columna 8: "));
    assert!(failure(&["jsonpath", "--query", "$["], "{}")[0].starts_with("Consulta: "));
    assert!(failure(&["url", "--action", "decodificar"], "%zz").len() == 1);
    assert!(failure(&["markdown-table"], "sin tabla").len() == 1);
    assert_eq!(failure(&["markdown-table"], " "), ["la entrada está vacía"]);
    let messages = failure(&["yaml-validate"], "a: 1\nb: [");
    assert!(messages[0].starts_with("No es válido: ") && messages[1].starts_with("Error "), "{messages:?}");
}

#[test]
fn warnings_come_with_the_result() {
    let outcome = run(&["data-convert", "--to", "toml"], &[br#"{"a": 1, "b": null}"#]).unwrap();
    assert_eq!(outcome.output.unwrap(), b"a = 1\n");
    assert!(outcome.messages.len() == 1 && outcome.messages[0].starts_with("aviso: "), "{:?}", outcome.messages);
    let outcome = run(&["base32-58", "--action", "decodificar"], &[b"74======"]).unwrap();
    assert_eq!((outcome.output.unwrap(), outcome.messages.len()), (b"ff\n".to_vec(), 1));
}

/// The screen warns about the text, but nobody asked for it.
#[test]
fn bytes_that_are_not_text_only_fail_as_text() {
    assert_eq!(result(&["hex-text", "--from", "hex", "--to", "binario"], "ff"), "11111111\n");
    assert_eq!(failure(&["hex-text", "--from", "hex"], "ff").len(), 1);
    assert_eq!(failure(&["hex-text", "--from", "hex", "--to", "binario"], "xx").len(), 1);
}

#[test]
fn reads_what_windows_writes() {
    let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("id\r\nñ\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let expected = b"[\n  {\n    \"id\": \"\xc3\xb1\"\n  }\n]\n";
    assert_eq!(run(&["csv-json"], &[&utf16]).unwrap().output.unwrap(), expected);
    assert_eq!(result(&["csv-json"], "\u{feff}id\nñ").as_bytes(), expected);
    // Here the mark is part of what has to be encoded.
    assert_eq!(result(&["base64"], "\u{feff}a"), "77u/YQ==\n");
}

#[test]
fn the_help_tells_the_options_and_their_values() {
    let help = find("escape").unwrap().help();
    for text in [
        "Uso: tools escape [opciones] [ARCHIVO]",
        "Para: json (por defecto), sql, shell",
        "Dialecto: estandar (por defecto), mysql (con --target sql)",
        "--per-line               Un argumento por línea (con --target shell)",
        "--no-quotes ",
        "--source TEXTO ",
    ] {
        assert!(help.contains(text), "{text}\n{help}");
    }
    assert!(matches!(find("escape").unwrap().parse(["--target".into(), "sql".into(), "--help".into()]), Ok(Command::Help)));
}
