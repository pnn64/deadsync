"""Run offline TLS controls against an ephemeral, loopback-only certificate chain."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from report import summarize

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = Path(os.environ.get("TLS_REFERENCE_TARGET", ROOT / "target/tls-check")).resolve()


def issue(directory, rsa=False):
    openssl = shutil.which("openssl")
    if not openssl and os.name == "nt":
        openssl = Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    if not openssl or not Path(openssl).is_file():
        raise SystemExit("OpenSSL 3 CLI needed only to issue the temporary test chain")

    def run(*args):
        result = subprocess.run([openssl, *args], cwd=directory, capture_output=True)
        if result.returncode:
            raise SystemExit(result.stderr.decode(errors="replace"))

    key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-noenc"]
    run("req", "-new", "-x509", *key, "-keyout", "ca.key", "-out", "ca.pem",
        "-subj", "/CN=DeadSync local test CA", "-days", "1",
        "-addext", "basicConstraints=critical,CA:TRUE",
        "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    if rsa:
        key = ["-newkey", "rsa:2048", "-noenc"]
    run("req", "-new", *key, "-keyout", "leaf.key", "-out", "leaf.csr",
        "-subj", "/CN=localhost")
    (directory / "extensions").write_text(
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n"
        "extendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n",
        encoding="ascii")
    run("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
        "-set_serial", "2", "-days", "1", "-extfile", "extensions",
        "-outform", "DER", "-out", "leaf.der")
    run("x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der")
    run("pkcs8", "-topk8", "-nocrypt", "-in", "leaf.key", "-outform", "DER",
        "-out", "key.der")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=0, help="also measure cycles and heap")
    parser.add_argument("--require-candidate", action="store_true",
                        help="fail if both sides are the same client type")
    args = parser.parse_args()
    if args.pairs < 0:
        parser.error("--pairs must be nonnegative")
    build = ["cargo", "build", "--release", "--locked", "--offline",
             "--manifest-path", HERE / "Cargo.toml", "--target-dir", OUT]
    exe = OUT / "release" / ("tls-reference" + (".exe" if os.name == "nt" else ""))
    env = {k: v for k, v in os.environ.items()
           if k.lower() not in ("all_proxy", "no_proxy", "https_proxy", "http_proxy")}
    if args.require_candidate:
        env["REQUIRE_TLS_CANDIDATE"] = "1"

    def run(executable, directory, *params, timeout=60):
        proc = subprocess.run([executable, *params], cwd=directory, env=env,
                              capture_output=True, timeout=timeout)
        messages = proc.stderr.decode(errors="replace")
        sys.stderr.write(messages)
        if proc.returncode:
            raise SystemExit(proc.returncode)
        identity = next(line for line in messages.splitlines() if line.startswith("reference="))
        return identity, proc.stdout

    subprocess.run(build, cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(prefix="deadsync-rsa-") as tmp:
        issue(Path(tmp), rsa=True)
        identity, _ = run(exe, tmp)
    with tempfile.TemporaryDirectory(prefix="deadsync-ec-") as tmp:
        issue(Path(tmp))
        run(exe, tmp)
        if args.pairs:
            for label, flags in [("cycles", []), ("allocations", ["--features", "allocations"])]:
                if flags:
                    subprocess.run(build + flags, cwd=ROOT, check=True)
                measured, output = run(exe, tmp, str(args.pairs), timeout=max(90, args.pairs * 4))
                if measured != identity:
                    raise SystemExit("changed TLS adapters between checks and measurement")
                path = OUT / f"{label}.csv"
                path.write_bytes(output)
                print(path)
            report = identity + "\n\n" + summarize(OUT, args.pairs)
            (OUT / "summary.md").write_text(report, encoding="utf-8")
            print(report)


if __name__ == "__main__":
    main()
