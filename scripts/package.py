"""Bundle the host binary and third-party notices with a local SHA-256 checksum."""
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
from zipfile import ZipFile, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parents[1]
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--offline", "--locked", "--format-version", "1"], cwd=ROOT))
exe = Path(metadata["target_directory"])/"release"/("mcp-on-demand.exe" if os.name=="nt" else "mcp-on-demand")
version = next(p["version"] for p in metadata["packages"] if p["name"]=="mcp-on-demand")
assert subprocess.check_output([exe,"version"],text=True).strip()==f"mcp-on-demand {version}"
arch = {"AMD64":"x86_64","ARM64":"aarch64"}.get(platform.machine(),platform.machine())
dist=ROOT/"dist"
dist.mkdir(exist_ok=True)
output = dist/f"mcp-on-demand-v{version}-{platform.system().lower()}-{arch}.zip"
with ZipFile(output,"w",ZIP_DEFLATED,strict_timestamps=False) as out:
    out.write(exe,exe.name)
    for file in ["README.md", "README.zh-CN.md", "CHANGELOG.md"]:
        out.write(ROOT/file,file)
    for pkg in metadata["packages"]:
        if not pkg["source"]:
            continue
        src=Path(pkg["manifest_path"]).parent
        main=src/"LICENSE-MIT"
        if not main.is_file():
            main=src/"LICENSE"
        assert "MIT" in pkg["license"] and main.is_file(), pkg["name"]
        for license_file in [main,*src.glob("LICENSE-UNICODE*")]:
            out.write(license_file,f"licenses/{pkg['name']}-{pkg['version']}/{license_file.name}")
digest = hashlib.sha256(output.read_bytes()).hexdigest()
output.with_suffix(".zip.sha256").write_text(f"{digest}  {output.name}\n",encoding="ascii")
print(output.name, digest)
