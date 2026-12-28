// Build the local installer from the bundled media tools.
import { existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { resolve } from "node:path";

for (const file of ["ffmpeg.exe", "ffprobe.exe", "FFMPEG-LICENSE.txt"]) {
  if (!existsSync(resolve("src-tauri", "resources", file))) {
    throw new Error(`Missing bundled resource: ${file}`);
  }
}
const cli = resolve("node_modules", "@tauri-apps", "cli", "tauri.js");
// Rust panic locations can contain the build account's absolute registry paths.
const remap = [
  "--remap-path-prefix=" + process.env.USERPROFILE + "=/build",
  "--remap-path-prefix=" + process.env.USERPROFILE.replaceAll("\\", "/") + "=/build",
];
const flags = [process.env.CARGO_ENCODED_RUSTFLAGS, ...remap].filter(Boolean).join("\x1f");
const result = spawnSync(process.execPath, [cli, "build", "--bundles", "nsis", ...process.argv.slice(2)], {
  stdio: "inherit",
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags },
});
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
