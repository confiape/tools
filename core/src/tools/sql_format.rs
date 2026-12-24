//! Formats SQL with the JavaScript library sql-formatter.

use std::sync::LazyLock;

use regex::Regex;

use crate::script::{Argument, Library, Script};
use crate::ui::Ui;
use crate::{Error, Result, js};

pub const DIALECTS: [(&str, &str); 12] = [
    ("sql", "SQL estándar"),
    ("postgresql", "PostgreSQL"),
    ("mysql", "MySQL"),
    ("mariadb", "MariaDB"),
    ("sqlite", "SQLite"),
    ("transactsql", "SQL Server (T-SQL)"),
    ("plsql", "Oracle (PL/SQL)"),
    ("bigquery", "BigQuery"),
    ("snowflake", "Snowflake"),
    ("redshift", "Redshift"),
    ("spark", "Spark"),
    ("trino", "Trino / Presto"),
];

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub dialect: &'static str,
    /// Spaces, or `None` for a tab.
    pub indent: Option<i32>,
    /// "upper", "lower" or "preserve".
    pub keywords: &'static str,
}

pub fn format_sql(script: &Script, source: &str, options: Options) -> Result<String> {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)Unexpected "(.*)" at line (\d+) column (\d+)"#).unwrap());
    let arguments = [
        Argument::Text(source),
        Argument::Text(options.dialect),
        Argument::Number(options.indent.unwrap_or(4)),
        Argument::Bool(options.indent.is_none()),
        Argument::Text(options.keywords),
    ];
    script.call("formatSql", &arguments).map_err(|message| {
        let Some(place) = PLACE.captures(&message) else {
            return Error::at("no se pudo interpretar el SQL; revisa paréntesis y comillas, o prueba otro dialecto", source, 0);
        };
        let number = |at: usize| place[at].parse::<usize>().unwrap_or(1).saturating_sub(1);
        let line = source.split_inclusive('\n').take(number(2)).map(str::len).sum::<usize>();
        // The column counts UTF-16 units.
        let mut units = 0;
        let column = source[line..].char_indices().find(|(_, c)| {
            units += c.len_utf16();
            units > number(3)
        });
        let offset = column.map_or(source.len(), |(at, _)| line + at);
        let found = js::head(place[1].split('\n').next().unwrap_or_default(), 30).to_owned();
        Error::at(format!("no se esperaba «{found}»; revisa comillas y paréntesis, o prueba otro dialecto"), source, offset)
    })
}

pub fn show(ui: &mut Ui) {
    let mut script = ui.state::<Option<Script>>();
    let options = ui.flow(|ui| {
        let dialect = DIALECTS[ui.select("dialect", "Dialecto", &DIALECTS.map(|(_, name)| name))].0;
        let keywords = ["upper", "lower", "preserve"][ui.labelled("keywords", "Palabras clave", &["MAYÚS", "minús", "Igual"])];
        let indent = [Some(2), Some(4), None][ui.labelled("indent", "Sangría", &["2", "4", "Tab"])];
        Options { dialect, indent, keywords }
    });
    let source = ui.text("source");
    let result = if js::is_blank(&source) {
        Ok(String::new())
    } else {
        script.take().map_or_else(|| Script::load(Library::Sql), Ok).map_err(Error::new).and_then(|loaded| format_sql(script.insert(loaded), &source, options))
    };
    ui.keep(script);
    if let Err(error) = &result {
        ui.error(error, "source");
    }
    ui.split(|ui| {
        ui.panel("source", "Entrada").lines(18).invalid(result.is_err()).placeholder("select id, name from users where active = true order by name");
        ui.output("Resultado", result.unwrap_or_default()).lines(18);
    });
    ui.note("Solo cambia espacios y, si lo eliges, las mayúsculas de las palabras clave. No comprueba que la consulta sea válida.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    const OPTIONS: Options = Options { dialect: "postgresql", indent: Some(2), keywords: "upper" };

    fn squash(sql: &str) -> String {
        sql.split_whitespace().collect::<String>().to_lowercase()
    }

    #[test]
    fn formats_and_changes_the_case_of_keywords_only() {
        let script = Script::load(Library::Sql).unwrap();
        assert_eq!(
            format_sql(&script, "select a, count(*) from Users u where u.Name = 'select  X' group by a", OPTIONS).unwrap(),
            "SELECT\n  a,\n  count(*)\nFROM\n  Users u\nWHERE\n  u.Name = 'select  X'\nGROUP BY\n  a"
        );
        assert_eq!(format_sql(&script, "Select 1", Options { keywords: "preserve", indent: None, ..OPTIONS }).unwrap(), "Select\n\t1");
    }

    #[test]
    fn only_changes_white_space_and_case_in_every_dialect() {
        let script = Script::load(Library::Sql).unwrap();
        let source = "with t as (select 1 as x) select t.x, 'a''b' as y -- note\nfrom t left join u on u.id = t.x /* c */ where t.x in (1,2) order by 1; insert into z (a) values (1);";
        for (dialect, _) in DIALECTS {
            assert_eq!(squash(&format_sql(&script, source, Options { dialect, ..OPTIONS }).unwrap()), squash(source), "{dialect}");
        }
    }

    #[test]
    fn understands_what_is_special_in_each_dialect() {
        let script = Script::load(Library::Sql).unwrap();
        let format = |source, dialect| format_sql(&script, source, Options { dialect, ..OPTIONS }).unwrap();
        assert!(format("select data->>'a', x::int from t where b = $1 and c = $$it's$$", "postgresql").contains("$$it's$$"));
        assert!(format("select `a b` from t limit 1", "mysql").contains("`a b`"));
        assert!(format("select [a b] from t where x = @p", "transactsql").contains("[a b]"));
    }

    #[test]
    fn locates_what_it_cannot_read() {
        let script = Script::load(Library::Sql).unwrap();
        let fail = |source| format_sql(&script, source, OPTIONS).unwrap_err();
        assert!(fail("select 1\nfrom t where a = 'x").message.starts_with("Línea 2, columna 18: "));
        assert_eq!(fail("select 'ñ🚀', 'x").offset, Some(17));
        assert!(fail("select (1").message.starts_with("Línea "));
    }

    #[test]
    fn keeps_working_after_an_error() {
        let mut tool = Driver::new(show);
        assert!(tool.type_in("source", "select (").error().is_some());
        tool.type_in("source", "select 1").choose("keywords", 1);
        assert_eq!(tool.output("Resultado"), "select\n  1");
    }
}
