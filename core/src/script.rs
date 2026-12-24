//! JavaScript libraries that have no good equivalent in Rust, run by QuickJS.
//! An engine exists only while the tool that needs it is open.

use std::io::Read;

use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Function, IntoJs, Runtime, Value};

/// Part of the stack of the thread that the scripts can use.
const STACK: usize = if cfg!(test) { 1024 * 1024 } else { 16 * 1024 * 1024 };

pub struct Script {
    // Before the runtime, because it is dropped first.
    context: Context,
    runtime: Runtime,
}

/// Bundles made by `scripts/js/build.mjs`.
#[derive(Debug, Clone, Copy)]
pub enum Library {
    /// sql-formatter. Gives `formatSql`.
    Sql,
    /// quicktype-core. Gives `generateTypes`.
    Types,
}

impl Script {
    /// The error is the message of an exception.
    pub fn load(library: Library) -> Result<Self, String> {
        let compressed: &[u8] = match library {
            Library::Sql => include_bytes!(concat!(env!("OUT_DIR"), "/sql")),
            Library::Types => include_bytes!(concat!(env!("OUT_DIR"), "/types")),
        };
        let mut source = String::new();
        flate2::read::DeflateDecoder::new(compressed).read_to_string(&mut source).map_err(|error| error.to_string())?;
        let runtime = Runtime::new().map_err(|error| error.to_string())?;
        runtime.set_max_stack_size(STACK);
        let context = Context::full(&runtime).map_err(|error| error.to_string())?;
        context.with(|ctx| ctx.eval::<(), _>(source).catch(&ctx).map_err(message))?;
        Ok(Self { context, runtime })
    }

    /// Calls a global function that gives a text, or a promise of one.
    pub fn call(&self, function: &str, arguments: &[Argument]) -> Result<String, String> {
        let result = self.context.with(|ctx| {
            let call = || {
                let function: Function = ctx.globals().get(function)?;
                let mut args = rquickjs::function::Args::new(ctx.clone(), arguments.len());
                for argument in arguments {
                    args.push_arg(*argument)?;
                }
                let result: Value = function.call_arg(args)?;
                match result.clone().into_promise() {
                    Some(promise) => promise.finish::<String>(),
                    None => result.get(),
                }
            };
            call().catch(&ctx).map_err(message)
        });
        self.runtime.run_gc();
        result
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Argument<'a> {
    Text(&'a str),
    Number(i32),
    Bool(bool),
}

impl<'js> IntoJs<'js> for Argument<'_> {
    fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        match self {
            Self::Text(text) => text.into_js(ctx),
            Self::Number(number) => number.into_js(ctx),
            Self::Bool(value) => value.into_js(ctx),
        }
    }
}

fn message(error: CaughtError) -> String {
    match error {
        CaughtError::Exception(exception) => exception.message().unwrap_or_default(),
        error => error.to_string(),
    }
}
