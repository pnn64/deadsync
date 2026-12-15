"""Run offline TLS controls against an ephemeral, loopback-only certificate chain."""
import argparse
import os
import platform
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

from report import summarize

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = Path(os.environ.get("TLS_REFERENCE_TARGET", ROOT / "target/tls-check")).resolve()


def openssl_path():
    openssl = shutil.which("openssl")
    if not openssl and os.name == "nt":
        openssl = Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    if not openssl or not Path(openssl).is_file():
        raise SystemExit("OpenSSL 3 CLI needed for the loopback fixtures")
    return openssl


def openssl_in(directory):
    openssl = openssl_path()

    def run(*args):
        result = subprocess.run([openssl, *args], cwd=directory, capture_output=True)
        if result.returncode:
            raise SystemExit(result.stderr.decode(errors="replace"))

    return run


def openssl_server(run, exe, directory, mode, count, *flags):
    openssl = openssl_path()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    command = [openssl, "s_server", "-accept", f"127.0.0.1:{port}", *flags,
               "-cert", "leaf.der", "-certform", "DER", "-key", "key.der", "-keyform", "DER",
               "-naccept", str(count), "-quiet"]
    with subprocess.Popen(command, cwd=directory, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as server:
        try:
            run(exe, directory, mode, str(port))
            server.wait(timeout=10)
        finally:
            if server.poll() is None:
                server.terminate()
            output, errors = server.communicate()
            if errors:
                sys.stderr.write(errors.decode(errors="replace"))
        if server.returncode:
            raise SystemExit("OpenSSL loopback server failed")
        return output


def check_legacy_master(run, exe, directory):
    # Rustls servers always negotiate EMS with a supporting client. Exercise
    # the original TLS 1.2 master secret with the existing OpenSSL test CLI.
    options = subprocess.run([openssl_path(), "s_server", "-help"], capture_output=True)
    if b"-no_ems" not in options.stderr + options.stdout:
        print("Skipping legacy master secret check, openssl lacks -no_ems", file=sys.stderr)
        return
    openssl_server(run, exe, directory, "--legacy-master", 4, "-www", "-tls1_2", "-no_ems",
                   "-cert_chain", "intermediate.pem", "-cipher", "ECDHE-RSA-AES128-GCM-SHA256")


def check_retry(run, exe, directory):
    for group in ("P-384", "X25519", "P-256"):
        # s_server 3.2.4 only challenged the first connection in each process.
        for side in ("reference", "native"):
            print(f"OpenSSL stateless retry with {group} ({side})", file=sys.stderr)
            output = openssl_server(run, exe, directory, f"--stateless-{side}", 1,
                                    "-tls1_3", "-stateless", "-groups", group,
                                    "-num_tickets", "0", "-ignore_unexpected_eof")
            if output != b"retry":
                raise SystemExit(f"Unexpected OpenSSL application data {output!r}")


def issue(directory, rsa=False, curve="prime256v1", rsa_bits=None, intermediate=False, ed25519=False, hosts=False):
    run = openssl_in(directory)
    if rsa_bits:
        run("req", "-new", "-x509", "-newkey", f"rsa:{rsa_bits}", "-noenc",
            "-subj", "/CN=localhost", "-keyout", "leaf.key", "-out", "leaf.der",
            "-outform", "DER", "-days", "1", "-sha256")
        for digest in ("sha256", "sha384", "sha512"):
            run("req", "-new", "-x509", "-key", "leaf.key", "-subj", "/CN=localhost",
                "-out", f"pss-{digest}.der", "-outform", "DER", "-days", "1",
                f"-{digest}", "-sigopt", "rsa_padding_mode:pss",
                "-sigopt", "rsa_pss_saltlen:digest")
        run("pkcs8", "-topk8", "-nocrypt", "-in", "leaf.key", "-outform", "DER",
            "-out", "key.der")
        return

    key = ["-newkey", "ec", "-pkeyopt", f"ec_paramgen_curve:{curve}", "-noenc"]
    if ed25519:
        key = ["-newkey", "ED25519", "-noenc"]
    run("req", "-new", "-x509", *key, "-keyout", "ca.key", "-out", "ca.pem",
        "-subj", "/CN=DeadSync local test CA", "-days", "1",
        "-addext", "basicConstraints=critical,CA:TRUE",
        "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    issuer = "ca"
    if intermediate:
        issuer = "intermediate"
        run("req", "-new", *key, "-keyout", "intermediate.key", "-out", "intermediate.csr",
            "-subj", "/CN=DeadSync issuing CA")
        (directory / "extensions").write_text(
            "basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign\n"
            "nameConstraints=critical,permitted;DNS:localhost\n", encoding="ascii")
        run("x509", "-req", "-in", "intermediate.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-set_serial", "3", "-days", "1", "-extfile", "extensions", "-out", "intermediate.pem")
        run("x509", "-in", "intermediate.pem", "-outform", "DER", "-out", "intermediate.der")
    if rsa:
        key = ["-newkey", "rsa:2048", "-noenc"]
    run("req", "-new", *key, "-keyout", "leaf.key", "-out", "leaf.csr",
        "-subj", "/CN=localhost")
    (directory / "extensions").write_text(
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n"
        "extendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1"
        + (",DNS:*.cache.test" if hosts else "") + "\n",
        encoding="ascii")
    run("x509", "-req", "-in", "leaf.csr", "-CA", f"{issuer}.pem", "-CAkey", f"{issuer}.key",
        "-set_serial", "2", "-days", "1", "-extfile", "extensions",
        "-outform", "DER", "-out", "leaf.der")
    run("x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der")
    run("pkcs8", "-topk8", "-nocrypt", "-in", "leaf.key", "-outform", "DER",
        "-out", "key.der")


def issue_certificates(directory):
    """Issue disposable server chains and certificates outside their validity interval."""
    run = openssl_in(directory)
    run("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
        "-noenc", "-keyout", "issuer.key", "-out", "issuer.csr", "-subj", "/CN=Local issuer")
    (directory / "issuer.ext").write_text(
        "basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign\n",
        encoding="ascii")
    run("x509", "-req", "-in", "issuer.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
        "-set_serial", "3", "-days", "1", "-extfile", "issuer.ext", "-out", "issuer.pem")
    run("x509", "-in", "issuer.pem", "-outform", "DER", "-out", "issuer.der")
    run("x509", "-req", "-in", "leaf.csr", "-CA", "issuer.pem", "-CAkey", "issuer.key",
        "-set_serial", "4", "-days", "1", "-extfile", "extensions",
        "-outform", "DER", "-out", "chained.der")
    (directory / "index").touch()
    (directory / "serial").write_text("10\n", encoding="ascii")
    (directory / "local.cnf").write_text(
        "[ca]\ndefault_ca=local\n[local]\ndatabase=index\nserial=serial\nnew_certs_dir=.\n"
        "certificate=ca.pem\nprivate_key=ca.key\ndefault_md=sha256\npolicy=names\n"
        "unique_subject=no\n[names]\ncommonName=supplied\n", encoding="ascii")
    for name, start, end in (("expired", "200101000000Z", "210101000000Z"),
                             ("future", "480101000000Z", "490101000000Z")):
        run("ca", "-batch", "-config", "local.cnf", "-startdate", start, "-enddate", end,
            "-in", "leaf.csr", "-extfile", "extensions", "-out", name + ".pem")
        run("x509", "-in", name + ".pem", "-outform", "DER", "-out", name + ".der")


def issue_proofs(directory):
    """Use only the disposable local certificates from issue_certificates."""
    run = openssl_in(directory)
    for name, request, ext in (("reversed", "leaf", "extensions"),
                               ("reversed-ca", "issuer", "issuer.ext")):
        run("ca", "-batch", "-config", "local.cnf", "-startdate", "320101000000Z",
            "-enddate", "300101000000Z", "-in", request + ".csr", "-extfile", ext,
            "-out", name + ".pem")
        run("x509", "-in", name + ".pem", "-outform", "DER", "-out", name + ".der")

    # Locate fields of the known, freshly issued X.509 v3 fixtures.
    def field(data, offset, tag):
        assert data[offset] == tag
        n = data[offset + 1]
        start = offset + 2
        if n >= 128:
            end = start + n - 128
            n = int.from_bytes(data[start:end], "big")
            start = end
        return start, start + n

    for source, suffix in (("leaf", ""), ("issuer", "-ca")):
        der = (directory / (source + ".der")).read_bytes()
        outer, _ = field(der, 0, 48)
        body, algorithm = field(der, outer, 48)
        _, version_end = field(der, body, 160)
        _, bits = field(der, algorithm, 48)
        signature, _ = field(der, bits, 3)

        def altered(label, index, value):
            copy = bytearray(der)
            copy[index] = value
            (directory / (label + suffix + ".der")).write_bytes(copy)

        altered("version", version_end - 1, 1)
        altered("mismatch", bits - 1, der[bits - 1] ^ 1)
        altered("broken", signature + 1, der[signature + 1] ^ 1)
        altered("unused", signature, 1)
        _, serial_end = field(der, version_end, 2)
        _, issuer = field(der, serial_end, 48)
        _, validity = field(der, issuer, 48)
        dates, subject = field(der, validity, 48)
        _, spki = field(der, subject, 48)
        _, extensions = field(der, spki, 48)
        # In these fixtures keyUsage follows basicConstraints. Give both
        # fields the basicConstraints OID without changing any lengths.
        key_usage = der.index(bytes.fromhex("0603551d0f"), extensions, algorithm)
        altered("duplicate", key_usage + 4, 19)
        start, _ = field(der, dates, 23)
        altered("badtime", start + 2, ord("9"))


def issue_policy(directory):
    """Reuse the local CA, signing requests and keys from issue_certificates."""
    run = openssl_in(directory)
    serial = 20

    def sign(name, request, signer, *extensions):
        nonlocal serial
        serial += 1
        (directory / "policy.ext").write_text("\n".join(extensions) + "\n", encoding="ascii")
        run("x509", "-req", "-in", request + ".csr", "-CA", signer + ".pem",
            "-CAkey", signer + ".key", "-set_serial", str(serial), "-days", "1",
            "-extfile", "policy.ext", "-out", name + ".pem")
        run("x509", "-in", name + ".pem", "-outform", "DER", "-out", name + ".der")

    leaf = "basicConstraints=critical,CA:FALSE"
    names = "subjectAltName=DNS:localhost,IP:127.0.0.1"
    ca = "basicConstraints=critical,CA:TRUE"
    critical = "1.2.3.4=critical,DER:05:00"
    sign("noeku", "leaf", "ca", leaf, names)
    sign("critical", "leaf", "ca", leaf, names, critical)
    sign("optional", "leaf", "ca", leaf, names, "1.2.3.4=DER:05:00")
    sign("emptyeku", "leaf", "ca", leaf, names, "2.5.29.37=DER:30:00")
    for name, usage in (("client", "clientAuth"), ("any", "anyExtendedKeyUsage"),
                        ("mixed", "clientAuth,codeSigning,serverAuth"),
                        ("other", "clientAuth,codeSigning,emailProtection,1.2.840.113549.1.1.1"),
                        ("repeat", "clientAuth,clientAuth"), ("custom", "2.999.10.1")):
        sign(name, "leaf", "ca", leaf, names, "extendedKeyUsage=" + usage)

    for name, ext in (("clientca", "extendedKeyUsage=clientAuth"),
                      ("otherca", "extendedKeyUsage=emailProtection,clientAuth"),
                      ("criticalca", critical),
                      ("permitted", "nameConstraints=critical,permitted;DNS:localhost,"
                       "permitted;IP:127.0.0.0/255.0.0.0"),
                      ("outside", "nameConstraints=critical,permitted;DNS:.example.test"),
                      ("excluded", "nameConstraints=critical,excluded;DNS:localhost"),
                      ("network", "nameConstraints=critical,excluded;IP:127.0.0.0/255.0.0.0")):
        sign(name, "issuer", "ca", ca, ext)
    sign("nonca", "issuer", "ca", leaf)
    run("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
        "-noenc", "-keyout", "child.key", "-out", "child.csr", "-subj", "/CN=Child issuer")
    sign("child", "child", "issuer", ca)
    sign("grandchild", "leaf", "child", leaf, names, "extendedKeyUsage=serverAuth")


def issue_paths(directory):
    run = openssl_in(directory)
    ec = ("ec", "-pkeyopt", "ec_paramgen_curve:prime256v1")
    ca = "basicConstraints=critical,CA:TRUE"
    leaf = "basicConstraints=critical,CA:FALSE"
    names = "subjectAltName=DNS:api.example.test,DNS:*.svc.example.test,IP:127.0.0.1,IP:::1"
    limits = ("nameConstraints=critical,permitted;DNS:.example.test,"
              "excluded;DNS:blocked.example.test,permitted;IP:127.0.0.0/255.0.0.0,"
              "permitted;IP:::1/ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")
    serial = 0

    def request(name, cn, kind=ec):
        run("req", "-new", "-newkey", *kind, "-noenc", "-keyout", f"{name}.key",
            "-out", f"{name}.csr", "-subj", f"/CN={cn}")

    def sign(name, key, issuer, *extensions):
        nonlocal serial
        serial += 1
        (directory / "extensions").write_text("\n".join(extensions) + "\n", encoding="ascii")
        signer = (["-CA", f"{issuer}.pem", "-CAkey", f"{issuer}.key"]
                  if issuer else ["-signkey", f"{key}.key"])
        run("x509", "-req", "-in", f"{key}.csr", *signer, "-days", "2",
            "-set_serial", str(serial), "-extfile", "extensions", "-out", f"{name}.pem")
        run("x509", "-in", f"{name}.pem", "-outform", "DER", "-out", f"{name}.der")

    request("root", "Local RSA CA", ("rsa:2048",))
    request("ec", "Local EC CA")
    request("issuer", "Issuing CA")
    request("wrong", "Issuing CA")
    request("child", "Subordinate CA")
    request("leaf", "cn.example.test")
    sign("root", "root", None, ca)
    sign("ec", "ec", None, ca)
    sign("limited", "root", None, ca, limits)
    sign("critical", "root", None, ca, "1.2.3.4=critical,DER:05:00")
    sign("unknown-ext", "leaf", "root", leaf, names, "1.2.3.4=critical,DER:05:00")
    sign("unknown-ca", "issuer", "root", ca, "1.2.3.4=critical,DER:05:00")
    sign("issuer", "issuer", "root", ca + ",pathlen:0", limits)
    sign("wrong", "wrong", "root", ca)
    sign("notca", "issuer", "root", leaf)
    sign("clientca", "issuer", "root", ca, "extendedKeyUsage=clientAuth")
    sign("child", "child", "issuer", ca)
    for issuer in ("root", "ec", "issuer", "child"):
        sign("via-" + issuer, "leaf", issuer, leaf, "extendedKeyUsage=serverAuth", names)
    sign("client", "leaf", "root", leaf, "extendedKeyUsage=clientAuth", names)
    sign("common", "leaf", "root", leaf)
    sign("outside", "leaf", "issuer", leaf, names + ",DNS:outside.test")
    sign("excluded", "leaf", "issuer", leaf, names + ",DNS:blocked.example.test")
    sign("network", "leaf", "issuer", leaf, names + ",IP:10.0.0.1")
    sign("other", "leaf", "root", leaf, names + ",DNS:outside.test")
    sign("wild", "leaf", "issuer", leaf, "subjectAltName=DNS:*.example.test")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=0, help="also measure cycles and heap")
    parser.add_argument("--win32", action="store_true",
                        help="run 32-bit Windows record or handshake comparisons")
    parser.add_argument("--record-cpu", choices=("pre-avx", "ssse3", "sse2", "no-aes", "no-clmul"),
                        help="limit native record features and, for --records, AWS-LC features")
    components = parser.add_mutually_exclusive_group()
    components.add_argument("--x25519", action="store_true",
                            help="compare X25519 and test it inside Rustls handshakes")
    components.add_argument("--p256", action="store_true",
                            help="compare P-256 and test it inside Rustls handshakes")
    components.add_argument("--p384", action="store_true",
                            help="compare P-384 and test it inside Rustls handshakes")
    components.add_argument("--mlkem", action="store_true",
                            help="compare ML-KEM-768 and hybrid X25519 exchanges in TLS 1.3")
    components.add_argument("--trust", action="store_true",
                            help="compare TLS server certificate path and identity checks")
    components.add_argument("--mldsa", action="store_true",
                            help="compare ML-DSA certificate paths and TLS 1.3 signatures")
    components.add_argument("--p521", action="store_true",
                            help="compare P-521 signatures and the NIST curve/digest matrix")
    components.add_argument("--ed25519", action="store_true",
                            help="compare Ed25519 certificate paths and TLS signature verification")
    components.add_argument("--rsa", action="store_true",
                            help="compare RSA PKCS#1 and PSS verification")
    components.add_argument("--x509", action="store_true",
                            help="compare X.509 DER and ECDSA verification")
    components.add_argument("--tls12", action="store_true",
                            help="compare TLS 1.2 ECDHE client streams on loopback")
    components.add_argument("--handshake", action="store_true",
                            help="compare TLS 1.3 client streams on loopback")
    components.add_argument("--hello", action="store_true",
                            help="compare TLS hello encoding and negotiation with Rustls")
    components.add_argument("--schedule", action="store_true",
                            help="compare TLS 1.3 transcripts, Finished and traffic secrets")
    components.add_argument("--kdf", action="store_true",
                            help="compare hashes and key derivation only")
    components.add_argument("--records", action="store_true",
                            help="compare AES-GCM and ChaCha20-Poly1305 records only, using Rustls handshakes")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--bounds", action="store_true",
                       help="compare fragmented handshake size limits and error precedence")
    modes.add_argument("--misplaced", action="store_true",
                       help="compare decoding of unexpected ClientHello extensions")
    modes.add_argument("--ordering", action="store_true",
                       help="compare unexpected handshake messages before and after key changes")
    modes.add_argument("--post", action="store_true",
                       help="compare encrypted post-handshake message handling")
    modes.add_argument("--ccs", action="store_true",
                       help="compare TLS 1.2 ChangeCipherSpec framing and record ordering")
    modes.add_argument("--resumption", action="store_true",
                       help="compare TLS 1.2 resumption parameters and ticket decoding")
    modes.add_argument("--encrypted", action="store_true",
                       help="compare TLS 1.3 EncryptedExtensions and authenticated alerts")
    modes.add_argument("--negotiation", action="store_true",
                       help="compare TLS 1.2 and 1.3 ServerHello parsing and negotiation")
    modes.add_argument("--selection", action="store_true",
                       help="compare TLS 1.3 ticket selection and rejection after retry")
    modes.add_argument("--retry", action="store_true",
                       help="compare TLS 1.3 cookies and negotiation after HelloRetryRequest")
    modes.add_argument("--keyshare", action="store_true",
                       help="compare TLS 1.2 ECDHE and TLS 1.3 key shares and retries")
    modes.add_argument("--requests", action="store_true",
                       help="compare CertificateRequest framing, authority names and duplicate extensions")
    modes.add_argument("--certwire", action="store_true",
                       help="compare Certificate lists, entry extensions and certificate status messages")
    modes.add_argument("--finished", action="store_true",
                       help="compare rejected Finished messages and the next handshake")
    modes.add_argument("--schemes", action="store_true",
                       help="also measure rejected signature schemes, wrong keys and malformed lengths")
    modes.add_argument("--proofs", action="store_true",
                       help="also measure handshake signature failures and invalid certificates")
    modes.add_argument("--policy", action="store_true",
                       help="also measure certificate purposes, alternate issuers and name constraints")
    modes.add_argument("--certificates", action="store_true",
                       help="also measure intermediate chains and rejected server certificates")
    modes.add_argument("--alpn", action="store_true",
                       help="also measure full and resumed connections selecting the last offered protocol")
    modes.add_argument("--auth", action="store_true",
                       help="also measure optional client certificate requests and rejection alerts")
    modes.add_argument("--renewal", action="store_true",
                       help="also measure TLS 1.2 stateless ticket renewal and reuse")
    modes.add_argument("--hosts", action="store_true",
                       help="also check host eviction and measure full and over-capacity session caches")
    modes.add_argument("--hints", action="store_true",
                       help="also measure ticketless TLS 1.3 reconnects for each key exchange group")
    modes.add_argument("--tickets", action="store_true",
                       help="also measure TLS 1.3 resumption with single, burst and stateless tickets")
    modes.add_argument("--rejections", action="store_true",
                       help="also measure connections rejecting damaged application records")
    modes.add_argument("--writes", action="store_true",
                       help="also measure empty I/O, retries, duplex I/O and multi-record reads and writes")
    modes.add_argument("--updates", action="store_true",
                       help="also measure TLS 1.3 key updates on established connections")
    modes.add_argument("--alerts", action="store_true",
                       help="benchmark client-side handling of peer alerts before ServerHello")
    modes.add_argument("--configuration", action="store_true",
                       help="benchmark trust configuration, SNI-disabled connections and ALPN")
    modes.add_argument("--paused", action="store_true",
                       help="benchmark interrupted TLS 1.2 and 1.3 handshake reads and writes")
    modes.add_argument("--applications", action="store_true",
                        help="benchmark pooled HTTPS and Twitch-style secure WebSocket messages")
    parser.add_argument("--require-candidate", action="store_true",
                        help="fail if both sides are the same client type")
    args = parser.parse_args()
    if args.win32 and (os.name != "nt" or not (args.records or args.tls12 or args.handshake)):
        parser.error("--win32 requires --records, --tls12 or --handshake on Windows")
    if args.record_cpu and not (args.records or args.handshake or args.tls12):
        parser.error("--record-cpu requires --records, --handshake or --tls12")
    if args.record_cpu and not args.win32 and platform.machine().lower() not in (
            "x86_64", "amd64", "x86", "i386", "i586", "i686"):
        parser.error("--record-cpu requires an x86 or x86-64 build")
    if args.pairs < 0:
        parser.error("--pairs must be nonnegative")
    component = next((name for name in ("records", "kdf", "tls12", "handshake", "hello", "x509", "mldsa", "p521", "ed25519", "trust", "rsa", "schedule", "x25519", "p256", "p384", "mlkem")
                      if getattr(args, name)), None)
    if args.bounds and component:
        parser.error("--bounds requires the full comparison")
    if args.misplaced and component:
        parser.error("--misplaced requires the full comparison")
    if args.ordering and component:
        parser.error("--ordering requires the full comparison")
    if args.post and component:
        parser.error("--post requires the full comparison")
    if args.ccs and component:
        parser.error("--ccs requires the full comparison")
    if args.resumption and component:
        parser.error("--resumption requires the full comparison")
    if args.encrypted and component:
        parser.error("--encrypted requires the full comparison")
    if args.negotiation and component:
        parser.error("--negotiation requires the full comparison")
    if args.selection and component:
        parser.error("--selection requires the full comparison")
    if args.retry and component:
        parser.error("--retry requires the full comparison")
    if args.keyshare and (component or not args.pairs):
        parser.error("--keyshare requires --pairs and the full comparison")
    if args.requests and (component or not args.pairs):
        parser.error("--requests requires --pairs and the full comparison")
    if args.certwire and (component or not args.pairs):
        parser.error("--certwire requires --pairs and the full comparison")
    if args.finished and (component or not args.pairs):
        parser.error("--finished requires --pairs and the full comparison")
    if args.schemes and (component or not args.pairs):
        parser.error("--schemes requires --pairs and the full comparison")
    if args.proofs and (component or not args.pairs):
        parser.error("--proofs requires --pairs and the full comparison")
    if args.policy and (component or not args.pairs):
        parser.error("--policy requires --pairs and the full comparison")
    if args.certificates and (component or not args.pairs):
        parser.error("--certificates requires --pairs and the full comparison")
    if args.alpn and (component or not args.pairs):
        parser.error("--alpn requires --pairs and the full comparison")
    if args.auth and (component or not args.pairs):
        parser.error("--auth requires --pairs and the full comparison")
    if args.renewal and (component or not args.pairs):
        parser.error("--renewal requires --pairs and the full comparison")
    if args.hosts and (component or not args.pairs):
        parser.error("--hosts requires --pairs and the full comparison")
    if args.hints and (component or not args.pairs):
        parser.error("--hints requires --pairs and the full comparison")
    if args.tickets and (component or not args.pairs):
        parser.error("--tickets requires --pairs and the full comparison")
    if args.rejections and (component or not args.pairs):
        parser.error("--rejections requires --pairs and the full comparison")
    if args.writes and (component or not args.pairs):
        parser.error("--writes requires --pairs and the full comparison")
    if args.updates and (component or not args.pairs):
        parser.error("--updates requires --pairs and the full comparison")
    if args.alerts and (component or not args.pairs):
        parser.error("--alerts requires --pairs and the full comparison")
    if args.configuration and (component or not args.pairs):
        parser.error("--configuration requires --pairs and the full comparison")
    if args.paused and (component or not args.pairs):
        parser.error("--paused requires --pairs and the full comparison")
    if args.applications and (component or not args.pairs):
        parser.error("--applications requires --pairs and both HTTP transports")
    if component and args.require_candidate:
        parser.error("a component alone cannot qualify as a replacement client")
    name = f"tls-{component}" if component else "tls-reference"
    if args.tls12:
        name = "tls-handshake"
    mode = next((name for name in ("paused", "applications", "configuration", "alerts", "updates", "writes", "rejections", "tickets", "hints", "hosts", "renewal", "auth", "alpn", "certificates", "policy", "proofs", "schemes", "finished", "certwire", "requests", "keyshare", "retry", "selection", "negotiation", "encrypted", "resumption", "ccs", "post", "ordering", "misplaced", "bounds")
                 if getattr(args, name)), None)
    workload = mode or component
    results = OUT / workload if workload else OUT
    build = ["cargo", "build", "--release", "--locked", "--offline", "--bin", name,
             "--manifest-path", HERE / "Cargo.toml", "--target-dir", OUT]
    exe = OUT / "release" / (name + (".exe" if os.name == "nt" else ""))
    env = {k: v for k, v in os.environ.items()
           if k.lower() not in ("all_proxy", "no_proxy", "https_proxy", "http_proxy")}
    if args.records or args.handshake or args.tls12:
        # Mask both implementations for the record microbenchmark. Clear
        # AVX and extended features in AWS-LC, all leaf 1 ECX bits for SSE2.
        for key in list(env):
            if key.upper() in ("OPENSSL_IA32CAP", "DEADSYNC_RECORD_CPU"):
                del env[key]
        if args.record_cpu:
            results = OUT / f"{component}-{args.record_cpu}"
            env["DEADSYNC_RECORD_CPU"] = args.record_cpu
            mask = {
                "pre-avx": 0x10000000,
                "no-clmul": 0x10000002,  # AES-NI without PCLMULQDQ
                "no-aes": 0x12000000,  # PCLMULQDQ without AES-NI
                "ssse3": 0x12000002,  # also clear AES-NI and PCLMULQDQ
                "sse2": 0xffffffff,
            }[args.record_cpu]
            # A global AWS-LC mask would also affect certificate verification
            # and key exchange. The handshake exercises native record dispatch
            # against the normal Rustls peer.
            if args.records:
                env["OPENSSL_ia32cap"] = f"~0x{mask:x}00000000:0"
    if args.bounds:
        env["DEADSYNC_TEST_BOUNDS"] = "1"
    if args.misplaced:
        env["DEADSYNC_TEST_MISPLACED"] = "1"
    if args.ordering:
        env["DEADSYNC_TEST_ORDERING"] = "1"
    if args.post:
        env["DEADSYNC_TEST_POST"] = "1"
    if args.ccs:
        env["DEADSYNC_TEST_CCS"] = "1"
    if args.resumption or args.ccs:
        env["DEADSYNC_TEST_RESUMPTION"] = "1"
    if args.encrypted:
        env["DEADSYNC_TEST_ENCRYPTED"] = "1"
    if args.negotiation or args.encrypted:
        env["DEADSYNC_TEST_NEGOTIATION"] = "1"
    if args.selection or args.negotiation or args.encrypted:
        env["DEADSYNC_TEST_SELECTION"] = "1"
    if args.retry:
        env["DEADSYNC_TEST_RETRY"] = "1"
        env["DEADSYNC_TEST_KEYSHARE"] = "1"
    if args.keyshare:
        env["DEADSYNC_TEST_KEYSHARE"] = "1"
    if args.requests:
        env["DEADSYNC_TEST_REQUESTS"] = "1"
    if args.certwire:
        env["DEADSYNC_TEST_CERTWIRE"] = "1"
    if args.finished:
        env["DEADSYNC_TEST_FINISHED"] = "1"
    if args.hosts:
        env["DEADSYNC_TEST_HOSTS"] = "1"
    if args.require_candidate:
        env["REQUIRE_TLS_CANDIDATE"] = "1"

    if args.win32:
        target = "i686-pc-windows-msvc"
        build += ["--target", target]
        exe = OUT / target / "release" / exe.name
        results = OUT / target / results.name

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
    with tempfile.TemporaryDirectory(prefix="deadsync-tls-") as tmp:
        if args.p521:
            for label, curve in [("p256", "prime256v1"), ("p384", "secp384r1"), ("p521", "secp521r1")]:
                directory = Path(tmp) if label == "p521" else Path(tmp) / label
                directory.mkdir(exist_ok=True)
                issue(directory, curve=curve)
                run_ssl = openssl_in(directory)
                for digest in ("sha256", "sha384", "sha512"):
                    run_ssl("dgst", f"-{digest}", "-sign", "leaf.key", "-out", f"{digest}.sig", "leaf.der")
                    run_ssl("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
                            "-set_serial", "4", "-days", "1", "-extfile", "extensions",
                            f"-{digest}", "-outform", "DER", "-out", f"{digest}.der")
        elif args.ed25519:
            issue(Path(tmp), ed25519=True)
        elif args.trust:
            issue_paths(Path(tmp))
        elif args.rsa:
            for bits in (2048, 3072, 4096):
                directory = Path(tmp) / str(bits)
                directory.mkdir()
                issue(directory, rsa_bits=bits)
        elif args.x509:
            for name, curve in [("p256", "prime256v1"), ("p384", "secp384r1"), ("rsa", None)]:
                directory = Path(tmp) / name
                directory.mkdir()
                issue(directory, rsa=curve is None, curve=curve or "prime256v1")
        elif args.tls12:
            for auth in ("rsa", "ecdsa"):
                path = Path(tmp) / auth
                path.mkdir()
                issue(path, rsa=auth == "rsa", intermediate=True)
            check_legacy_master(run, exe, Path(tmp) / "rsa")
        elif not (args.kdf or args.mldsa):
            # Use fixed-width RSA signatures for key exchange and transcript comparisons.
            fixed_width = component in ("handshake", "hello", "schedule", "p256", "p384", "x25519", "mlkem")
            with tempfile.TemporaryDirectory(prefix="deadsync-peer-") as other:
                issue(Path(other), rsa=not fixed_width, hosts=args.hosts)
                if args.certificates or args.policy or args.proofs:
                    issue_certificates(Path(other))
                if args.policy:
                    issue_policy(Path(other))
                if args.proofs:
                    issue_proofs(Path(other))
                run(exe, other)
            if args.hello:
                for scheme in (0x0904, 0x0905, 0x0906):
                    with tempfile.TemporaryDirectory(prefix="deadsync-mldsa-") as other:
                        (Path(other) / "mldsa.id").write_text(str(scheme), encoding="ascii")
                        run(exe, other)
            if (args.hello or args.schemes or args.finished or args.paused or args.certwire or args.requests
                    or args.keyshare or args.encrypted or args.resumption or args.ccs or args.post or args.ordering
                    or args.misplaced or args.bounds):
                with tempfile.TemporaryDirectory(prefix="deadsync-p384-") as other:
                    issue(Path(other), curve="secp384r1")
                    run(exe, other)
                with tempfile.TemporaryDirectory(prefix="deadsync-p521-") as other:
                    issue(Path(other), curve="secp521r1")
                    run(exe, other)
                with tempfile.TemporaryDirectory(prefix="deadsync-ed25519-") as other:
                    issue(Path(other), ed25519=True)
                    run(exe, other)
            issue(Path(tmp), rsa=fixed_width, intermediate=args.hello or args.handshake, hosts=args.hosts)
            if args.certificates or args.policy or args.proofs:
                issue_certificates(Path(tmp))
            if args.policy:
                issue_policy(Path(tmp))
            if args.proofs:
                issue_proofs(Path(tmp))
        if args.retry:
            check_retry(run, exe, tmp)
        identity, _ = run(exe, tmp)
        if args.pairs:
            results.mkdir(exist_ok=True)
            for label, flags in [("cycles", []), ("allocations", ["--features", "allocations"])]:
                if flags:
                    subprocess.run(build + flags, cwd=ROOT, check=True)
                flags = [mode] if mode else []
                measured, output = run(exe, tmp, str(args.pairs), *flags, timeout=max(90, args.pairs * 4))
                if measured != identity:
                    raise SystemExit("changed TLS adapters between checks and measurement")
                path = results / f"{label}.csv"
                path.write_bytes(output)
                print(path)
            report = identity + "\n\n" + summarize(results, args.pairs, component=workload)
            (results / "summary.md").write_text(report, encoding="utf-8")
            print(report)


if __name__ == "__main__":
    main()
