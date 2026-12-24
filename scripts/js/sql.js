import { bigquery, formatDialect, mariadb, mysql, plsql, postgresql, redshift, snowflake, spark, sql, sqlite, transactsql, trino } from "sql-formatter";

const dialects = { sql, postgresql, mysql, mariadb, sqlite, transactsql, plsql, bigquery, snowflake, redshift, spark, trino };

globalThis.formatSql = (source, dialect, tab, tabs, keywords) => {
  try {
    return format(source, dialect, tab, tabs, keywords);
  } catch (error) {
    // It cuts the text in the middle of a character, which cannot leave the script.
    throw new Error(error.message.toWellFormed());
  }
};

const format = (source, dialect, tab, tabs, keywords) =>
  formatDialect(source, {
    dialect: dialects[dialect],
    tabWidth: tab,
    useTabs: tabs,
    keywordCase: keywords,
    dataTypeCase: keywords,
    functionCase: "preserve",
    linesBetweenQueries: 1,
  });
