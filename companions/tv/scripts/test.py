"""Host Java protocol tests; no device, credentials or external service is contacted."""
import hashlib
import os
from pathlib import Path
import subprocess
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "out" / "tests"
OUT.mkdir(parents=True, exist_ok=True)
JAR = OUT / "json-20240303.jar"
SHA = "3cf6cd6892e32e2b4c1c39e0f52f5248a2f5b37646fdfbb79a66b46b618414ed"
if not JAR.exists():
    with urllib.request.urlopen("https://repo.maven.apache.org/maven2/org/json/json/20240303/json-20240303.jar", timeout=30) as response:
        data = response.read(1024 * 1024)
    if hashlib.sha256(data).hexdigest() != SHA:
        raise RuntimeError("JSON test dependency checksum mismatch")
    JAR.write_bytes(data)
if hashlib.sha256(JAR.read_bytes()).hexdigest() != SHA:
    raise RuntimeError("JSON test dependency checksum mismatch")
names = ["AmbientState", "Readings", "PhotoCatalog", "PhotoSyncStore", "PhotoServiceSecurity", "VoiceEvents", "MascotEvents", "VoiceDelivery", "SseFrames", "NoticeFeed", "Config", "VoiceDataRoutes", "CameraRoutes"]
sources = [ROOT / "app/src/main/java/org/moli/tv" / (name + ".java") for name in names]
tests = sorted((ROOT / "tests").glob("*Test.java"))
subprocess.run(["javac", "-encoding", "UTF-8", "-cp", str(JAR), "-d", str(OUT), *map(str, sources), str(ROOT / "tests/stubs/android/content/Context.java"), *map(str, tests)], check=True)
for test in tests:
    subprocess.run(["java", "-cp", str(OUT) + os.pathsep + str(JAR), "org.moli.tv." + test.stem, str(OUT)], check=True)
