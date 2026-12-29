"""Build local-only disposable SensorManager + Camera2 verification APK."""
import os
from pathlib import Path
from subprocess import run
from zipfile import ZipFile

src = Path(__file__).resolve().parent
out = src.parents[2] / "target/remu-hw-probe"
out.mkdir(exist_ok=True, parents=True)
sdk = Path(os.environ.get("ANDROID_HOME", Path(os.environ["LOCALAPPDATA"]) / "Android/Sdk"))
bt = sdk / "build-tools/36.0.0"
jar = sdk / "platforms/android-36/android.jar"


def call(*args):
    run([str(a) for a in args], cwd=out, check=True)


if not (out / "fixture.jks").exists():
    call("keytool", "-genkeypair", "-keystore", "fixture.jks", "-storepass", "fixture",
         "-keypass", "fixture", "-alias", "probe", "-keyalg", "RSA", "-validity", 90,
         "-dname", "CN=Disposable REMU HW fixture")

call("javac", "--release", "8", "-cp", jar, "-d", out, src / "MainActivity.java")
classes = [str(p.relative_to(out)) for p in (out / "dev/remu/hwprobe").glob("*.class")]
call(bt / "d8.bat", "--lib", jar, "--min-api", 28, "--output", out, *classes)
call(bt / "aapt2.exe", "link", "-I", jar, "--manifest", src / "AndroidManifest.xml",
     "--version-code", "1", "--version-name", "1.0", "-o", "unsigned.apk")
with ZipFile(out / "unsigned.apk", "a") as apk:
    apk.write(out / "classes.dex", "classes.dex")
call(bt / "zipalign.exe", "-f", "4", "unsigned.apk", "aligned.apk")
call(bt / "apksigner.bat", "sign", "--ks", "fixture.jks", "--ks-pass",
     "pass:fixture", "--out", "hw-probe.apk", "aligned.apk")
print("BUILT:", out / "hw-probe.apk")
