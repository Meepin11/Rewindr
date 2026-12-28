// Run from the project root. A fresh destination prevents stale files from
// earlier candidates from entering a public source snapshot.
import fs from "node:fs";
import path from "node:path";

const files = [
  ".gitignore", "README.md", "CONTRIBUTING.md", "CHANGELOG.md", "LICENSE",
  "THIRD_PARTY_LICENSES.txt", "THIRD_PARTY_NOTICES.md",
  "package.json", "package-lock.json", "tsconfig.json", "vite.config.ts", "index.html",
  "scripts/prepare-ffmpeg.mjs", "scripts/release.mjs", "scripts/stage-source.mjs",
  "src-tauri/Cargo.toml", "src-tauri/Cargo.lock", "src-tauri/build.rs",
  "src-tauri/tauri.conf.json", "src-tauri/resources/FFMPEG-LICENSE.txt",
  "src-tauri/assets/clip.wav", "src-tauri/capabilities/default.json",
  ".github/ISSUE_TEMPLATE/bug_report.md", ".github/ISSUE_TEMPLATE/feature_request.md",
  ...["FIRST_LAUNCH", "LIMITATIONS", "MANUAL_TESTS", "PRIVACY", "RELEASING", "TROUBLESHOOTING"]
    .map(name => `docs/${name}.md`),
];
for (const [dir, extension] of [["src", /\.(tsx?|css)$/], ["src-tauri/src", /\.rs$/],
  ["src-tauri/tests", /\.rs$/], ["src-tauri/icons", /\.(png|ico|icns)$/]]) {
  for (const entry of fs.readdirSync(dir, {recursive: true, withFileTypes: true})) {
    const file = path.join(entry.parentPath, entry.name);
    if (entry.isSymbolicLink()) throw Error(`Unexpected link: ${file}`);
    if (entry.isFile() && extension.test(file) && !file.split(path.sep).some(p => p.startsWith("."))) {
      files.push(file);
    }
  }
}
const destination = process.argv[2];
if (!destination) throw Error("Provide a new destination directory.");
fs.mkdirSync(destination);
for (const file of files) {
  if (!fs.lstatSync(file).isFile()) throw Error(`Expected regular file: ${file}`);
  const target = path.join(destination, file);
  fs.mkdirSync(path.dirname(target), {recursive: true});
  fs.copyFileSync(file, target, fs.constants.COPYFILE_EXCL);
}
console.log(`Staged ${files.length} files. Review before publication.`);
