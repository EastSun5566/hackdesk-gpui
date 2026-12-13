// Prints the Rust table in crates/markdown/src/code/languages_table.rs from
// @codemirror/language-data, the language list HackDesk uses (MIT, Marijn Haverbeke and others).
//
//   npm pack @codemirror/language-data && tar xzf codemirror-language-data-*.tgz
//   node xtask/scripts/code-languages.mjs package/dist/index.js > table.txt
//
// It runs the package's list with a stub that records each language's name, aliases and
// extensions, and leaves out the loaders.
import { readFileSync } from 'node:fs';
const src = readFileSync(process.argv[2], 'utf8');
const specs = [];
const LanguageDescription = { of: (s) => { specs.push(s); return s; } };
const body = src.replace(/^import .*$/gm, '').replace(/^export .*$/gm, '').replace(/\/\*@__PURE__\*\//g, '');
new Function('LanguageDescription', 'LanguageSupport', 'StreamLanguage', body + '\n;return languages;')(LanguageDescription, class {}, { define() {} });
const q = (s) => JSON.stringify(s);
let out = '';
for (const s of specs) {
  const alias = (s.alias || []).concat(s.name).map((a) => a.toLowerCase());
  out += `    Language { name: ${q(s.name)}, aliases: &[${alias.map(q).join(', ')}], extensions: &[${(s.extensions || []).map(q).join(', ')}] },\n`;
}
process.stdout.write(out);
console.error(specs.length + ' languages');
