import { CSharpTargetLanguage } from "quicktype-core/dist/esm/language/CSharp/index.js";
import { GoTargetLanguage } from "quicktype-core/dist/esm/language/Golang/index.js";
import { KotlinTargetLanguage } from "quicktype-core/dist/esm/language/Kotlin/index.js";
import { RustTargetLanguage } from "quicktype-core/dist/esm/language/Rust/index.js";
import { TypeScriptTargetLanguage } from "quicktype-core/dist/esm/language/TypeScriptFlow/index.js";
import { InputData, jsonInputForTargetLanguage } from "quicktype-core/dist/esm/input/Inputs.js";
import { quicktype } from "quicktype-core/dist/esm/Run.js";

const languages = { typescript: TypeScriptTargetLanguage, rust: RustTargetLanguage, csharp: CSharpTargetLanguage, kotlin: KotlinTargetLanguage, go: GoTargetLanguage };

globalThis.generateTypes = async (json, name, language, options, inferDateTimes) => {
  const lang = new languages[language]();
  const input = jsonInputForTargetLanguage(lang);
  await input.addSource({ name, samples: [json] });
  const inputData = new InputData();
  inputData.addInput(input);
  const { lines } = await quicktype({ inputData, lang, rendererOptions: JSON.parse(options), inferDateTimes });
  return lines.join("\n");
};
