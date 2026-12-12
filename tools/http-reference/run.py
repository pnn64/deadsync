"""Compare the previous HTTP client with deadlib-net on loopback."""
import argparse
import gzip
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target/http-reference" / sys.platform
BASE = "2f2a50974e82af8933c542df39475180d4238f7d"


def original(path):
    return subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target")
    parser.add_argument("--pairs", type=int, default=32)
    parser.add_argument("--allocations", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    (OUT / "Cargo.lock").write_bytes(original("Cargo.lock"))
    for name in ("cycles.rs", "allocations.rs"):
        shutil.copyfile(HERE.parent / "serial-reference" / name, OUT / name)
    shutil.copyfile(HERE / "main.rs", OUT / "main.rs")
    (OUT / "body.gz").write_bytes(gzip.compress(b"0123456789abcdef" * 4096, mtime=0))
    openssl = ["openssl"] if shutil.which("openssl") else ["wsl.exe", "-d", "Debian", "--", "openssl"]
    cert_files = ("server.der", "key.der")
    if not all((OUT / path).exists() for path in cert_files) or subprocess.run(
        openssl + ["x509", "-inform", "DER", "-in", "server.der", "-noout", "-checkend", "3600"],
        cwd=OUT, stdout=subprocess.DEVNULL,
    ).returncode:
        # A local test-only certificate. No system trust settings are changed.
        subprocess.run(openssl + ["req", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                       "-x509", "-nodes", "-days", "30", "-subj", "/CN=localhost",
                       "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost",
                       "-addext", "basicConstraints=critical,CA:FALSE", "-outform", "DER",
                       "-out", "server.der", "-keyout", "server.pem"], cwd=OUT, check=True)
        subprocess.run(openssl + ["pkcs8", "-topk8", "-nocrypt", "-in", "server.pem",
                       "-outform", "DER", "-out", "key.der"], cwd=OUT, check=True)
    manifest = original("crates/deadlib-net/Cargo.toml").decode().splitlines()
    dependency = next(line for line in manifest if line.startswith("ureq ="))
    (OUT / "Cargo.toml").write_text("""
[workspace]
[package]
name = "http-reference"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "http-reference"
path = "main.rs"
[features]
allocations = []
baseline = []
[dependencies]
""" + dependency + """
rustls = { version = "=0.23.48", default-features = false, features = ["std","aws-lc-rs","tls12","logging"] }
deadlib-net = { path = "../../../crates/deadlib-net" }
[profile.release]
opt-level = 3
lto = true
panic = "abort"
""", encoding="utf-8")
    win7 = args.target and "-win7-" in args.target
    cmd = ["cargo", "+nightly", "run", "-Zbuild-std=std,panic_abort"] if win7 else ["cargo", "run"]
    cmd.extend(["--release", "--offline", "--manifest-path", str(OUT / "Cargo.toml")])
    if args.target:
        cmd.extend(["--target", args.target])
    if args.allocations:
        cmd.extend(["--features", "allocations"])
    if args.baseline:
        cmd.extend(["--features", "baseline"])
    env = {k: v for k, v in os.environ.items() if k.lower() not in ("http_proxy", "https_proxy", "all_proxy")}
    subprocess.run(cmd + ["--", str(args.pairs)], cwd=ROOT, env=env, check=True)


if __name__ == "__main__":
    main()
