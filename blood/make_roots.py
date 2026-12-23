#!/usr/bin/env python3
"""Writes roots.blood from the webpki-roots crate: python3 make_roots.py ~/.cargo/registry/src/*/webpki-roots-1.0.11"""
import re, sys, os

# Authorities that can't be used here, and why.
LEFT_OUT = {
    "TUBITAK Kamu SM SSL Kok Sertifikasi - Surum 1": "Mozilla trusts it for .tr names only, a limit that can't be written down here",
    "e-Szigno TLS Root CA 2023": "it has a P-521 key, which Blood 0.0.19 can't read",
}
crate = sys.argv[1]
version = re.search(r"webpki-roots-([\d.]+)", crate).group(1)
kept, left = [], []
for part in open(os.path.join(crate, "src/lib.rs")).read().split("/*")[1:]:
    pem = re.search(r"-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----", part, re.S)
    if not pem:
        continue
    name = next((n for n in LEFT_OUT if n in part.split("-----BEGIN")[0]), None)
    if name:
        left.append(name)
    elif "name_constraints: Some" in part:
        sys.exit("a new authority is limited to some names: decide what to do with it")
    else:
        kept.append("\n".join(line.strip().lstrip("*").strip() for line in pem.group(0).split("\n")))
if sorted(left) != sorted(LEFT_OUT):
    sys.exit(f"expected to leave out {sorted(LEFT_OUT)}, found {sorted(left)}")
reasons = "\n".join(f"/// - {n}: {why}." for n, why in LEFT_OUT.items())
open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "roots.blood"), "w").write(f'''/// The sites' certificate authorities Pawket trusts: Mozilla's list, from the webpki-roots {version} crate
/// that the Rust version is built with (Community Data License Agreement - Permissive - 2.0,
/// https://cdla.dev/permissive-2-0/). Made by `make_roots.py`; don't edit it by hand. Left out:
{reasons}
namespace pawket_blood

/// These authorities instead of the system's, on every system. macOS also takes a tenth of a second
/// to list its own.
pub layer MozillaRoots: std.sys.TlsRoots {{
    fn system_roots() -> std.sys.RootSource fails {{ std.sys.IoError }} {{
        let pem: [u8] = ROOTS_PEM
        let bytes = std.bytes.Bytes.with_capacity(pem.len)
        bytes.push_bytes(pem)
        std.sys.RootSource.Pem {{ bytes }}
    }}
}}

const ROOTS_COUNT: u64 = {len(kept)}

const ROOTS_PEM: str = r#"{chr(10).join(kept)}
"#

test "every authority in the list can be used" {{
    provide {{ MozillaRoots }} {{
        let store = tls.TrustStore.system()?
        assert store.anchors.len() == ROOTS_COUNT && store.skipped == 0
    }}
}}
''')
print(f"{len(kept)} authorities, {len(left)} left out")
