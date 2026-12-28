// Copies FFmpeg (ffmpeg.exe, ffprobe.exe + licence) into src-tauri/resources so the installer can bundle it.
// Source order: $REWIND_FFMPEG_SRC (a folder containing the .exe files) -> winget "Gyan.FFmpeg.Essentials" -> PATH.
// Install the official build first with:  winget install Gyan.FFmpeg.Essentials
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const dest = path.resolve("src-tauri", "resources");
fs.mkdirSync(dest, { recursive: true });

function* candidates() {
  if (process.env.REWIND_FFMPEG_SRC) yield process.env.REWIND_FFMPEG_SRC;
  const local = process.env.LOCALAPPDATA;
  if (local) {
    const pk = path.join(local, "Microsoft", "WinGet", "Packages");
    if (fs.existsSync(pk)) {
      for (const d of fs.readdirSync(pk).filter((n) => n.startsWith("Gyan.FFmpeg.Essentials"))) {
        const root = path.join(pk, d);
        for (const sub of fs.readdirSync(root)) yield path.join(root, sub, "bin");
      }
    }
  }
  for (const p of (process.env.PATH ?? "").split(path.delimiter)) yield p;
}

let src = null;
for (const c of candidates()) {
  if (c && fs.existsSync(path.join(c, "ffmpeg.exe")) && fs.existsSync(path.join(c, "ffprobe.exe"))) { src = c; break; }
}
if (!src) {
  console.error("Could not find ffmpeg.exe and ffprobe.exe.\nInstall them with:  winget install Gyan.FFmpeg.Essentials\n(or set REWIND_FFMPEG_SRC to the folder that contains them)");
  process.exit(1);
}
console.log("Using FFmpeg from:", src);
for (const f of ["ffmpeg.exe", "ffprobe.exe"]) {
  const out = execFileSync(path.join(src, f), ["-version"]).toString().split("\n")[0];
  console.log(" ", f, "->", out.trim());
  fs.copyFileSync(path.join(src, f), path.join(dest, f));
}
const lic = path.join(src, "..", "LICENSE");
fs.copyFileSync(fs.existsSync(lic) ? lic : path.join(src, "..", "README.txt"), path.join(dest, "FFMPEG-LICENSE.txt"));
console.log("Copied to", dest);
