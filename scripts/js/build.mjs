// Bundles the JavaScript libraries that run inside QuickJS into core/data/js.
// They are installed in the folder of the Tauri version, or wherever the first argument says.
//
//   node scripts/js/build.mjs [folder with node_modules]
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const libraries = resolve(process.argv[2] ?? join(here, "../../../tools-tauri"));
const require = createRequire(join(libraries, "package.json"));
const { rolldown } = await import(createRequire(require.resolve("vite")).resolve("rolldown"));

/** Some CommonJS modules look for this function before exporting anything. */
const BANNER = "var require = () => { throw new Error('require'); };";

/** quicktype's list of every language it knows. The entry has the ones that are used. */
const onlyUsedLanguages = {
  name: "only-used-languages",
  load(id) {
    if (!/quicktype-core\/dist\/esm\/language\/All\.js$/.test(id)) return null;
    return "export const all = []; const no = () => { throw new Error('unknown language'); }; export { no as languageNamed, no as isLanguageName, no as isLanguageDisplayName };";
  },
};

/** License of each package with code in the bundles. */
const licenses = new Map();

function addLicense(module) {
  let folder = dirname(module);
  while (!existsSync(join(folder, "package.json")) || !JSON.parse(readFileSync(join(folder, "package.json"), "utf8")).version) {
    if (folder === dirname(folder)) return;
    folder = dirname(folder);
  }
  const { name, version, license } = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
  const files = readdirSync(folder).filter((file) => /^(licen[cs]e|notice)/i.test(file));
  const texts = files.map((file) => readFileSync(join(folder, file), "utf8").trim());
  licenses.set(`${name} ${version}: ${license}`, texts.join("\n\n") || `Licencia ${license}. El paquete no trae su texto.`);
}

for (const name of ["sql", "types"]) {
  const bundle = await rolldown({
    input: join(here, `${name}.js`),
    platform: "browser",
    resolve: { modules: [join(libraries, "node_modules"), "node_modules"] },
    plugins: [onlyUsedLanguages],
    onLog(level, log, handle) {
      if (level === "warn") console.warn(`${name}: ${log.code} ${log.message.split("\n")[0]}`);
      else handle(level, log);
    },
  });
  const { output } = await bundle.write({ file: join(here, `../../core/data/js/${name}.js`), format: "iife", minify: true, banner: BANNER });
  for (const module of output[0].moduleIds) if (module.includes("node_modules")) addLicense(module);
  console.log(name, output[0].code.length, output[0].imports);
}

const list = [...licenses].sort();
const line = "=".repeat(80);
const text = [...list.map(([name]) => name), ...list.map(([name, license]) => `\n${line}\n${name}\n\n${license}`)].join("\n");
writeFileSync(join(here, "../../core/data/js/LICENSES.txt"), text + "\n");
