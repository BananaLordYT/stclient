#!/usr/bin/env python3
"""Checks every unobfuscated (26.x+) Social mod jar in dist/ against every Minecraft release in its
range, using Mojang's official client jars: every class, method, field and mixin target the jar uses
must exist. Exits non-zero if anything is missing. Jars are downloaded once into run/mcjars."""
import glob, hashlib, json, os, re, subprocess, sys, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CACHE = os.path.join(ROOT, "run", "mcjars")
MANIFEST = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"

def ver(v): return tuple(int(x) for x in v.split("."))

def in_range(v, rng):
    for op, b in re.findall(r"(>=|<=|<|>)\s*([0-9.]+)", rng):
        a, b = ver(v), ver(b)
        if not {">=": a >= b, "<=": a <= b, "<": a < b, ">": a > b}[op]: return False
    return True

def fetch(url, out, sha1):
    if not (os.path.exists(out) and hashlib.sha1(open(out, "rb").read()).hexdigest() == sha1):
        urllib.request.urlretrieve(url, out + ".part")
        if hashlib.sha1(open(out + ".part", "rb").read()).hexdigest() != sha1: sys.exit(f"bad download {url}")
        os.replace(out + ".part", out)

def classpath(entry):
    d = json.load(urllib.request.urlopen(entry["url"]))
    c = d["downloads"]["client"]
    jars = [os.path.join(CACHE, f"client-{entry['id']}.jar")]
    fetch(c["url"], jars[0], c["sha1"])
    for lib in d["libraries"]:
        a = lib.get("downloads", {}).get("artifact")
        if lib["name"].startswith("com.mojang:") and a and a["url"].startswith("https://libraries.minecraft.net/"):
            out = os.path.join(CACHE, "lib-" + os.path.basename(a["path"]))
            fetch(a["url"], out, a["sha1"]); jars.append(out)
    return ":".join(jars)

def main():
    os.makedirs(CACHE, exist_ok=True)
    releases = [v for v in json.load(urllib.request.urlopen(MANIFEST))["versions"] if v["type"] == "release" and re.fullmatch(r"[0-9.]+", v["id"])]
    asm = sorted(glob.glob(os.path.expanduser("~/.gradle/caches/modules-2/files-2.1/org.ow2.asm/asm/9.*/*/asm-9.*.jar")))
    asm = [a for a in asm if "sources" not in a]
    asm.sort(key=lambda a: [int(x) for x in re.findall(r"\d+", os.path.basename(a))])  # 9.10 is newer than 9.6
    if not asm: sys.exit("ASM not found in the Gradle cache")
    bad = checked = 0
    for props in sorted(glob.glob(os.path.join(ROOT, "versions", "*", "gradle.properties"))):
        p = dict(l.strip().split("=", 1) for l in open(props) if "=" in l)
        if p.get("unobfuscated") != "true": continue
        jars = glob.glob(os.path.join(ROOT, "dist", f"stclient-social-mc{p['label']}-*.jar"))
        if len(jars) != 1: print(f"expected one jar for {p['label']}, found {len(jars)}"); bad += 1; continue
        for r in [v for v in releases if in_range(v["id"], p["range"])]:
            res = subprocess.run(["java", "-cp", asm[-1], os.path.join(ROOT, "test-backend", "RefCheck.java"), jars[0], classpath(r)], capture_output=True, text=True)
            ok = res.returncode == 0
            print(f"{os.path.basename(jars[0])} on {r['id']}: {'OK' if ok else 'MISSING'}")
            if not ok: print(res.stdout + res.stderr); bad += 1
            checked += 1
    if checked == 0: sys.exit("nothing checked")
    sys.exit(1 if bad else 0)

main()
