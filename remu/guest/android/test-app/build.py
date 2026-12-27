"""Build local-only disposable debug fixtures using standalone SDK tools."""
import os
from pathlib import Path
from subprocess import run
from zipfile import ZipFile

src = Path(__file__).resolve().parent
out = src.parents[2] / "target/remu-probe"
out.mkdir(exist_ok=True, parents=True)
sdk = Path(os.environ.get("ANDROID_HOME", Path(os.environ["LOCALAPPDATA"]) / "Android/Sdk"))
bt = sdk / "build-tools/36.0.0"
jar = sdk / "platforms/android-36/android.jar"
clang = sdk / "ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe"


def call(*args):
    run([str(a) for a in args], cwd=out, check=True)


if not (out / "fixture.jks").exists():
    call("keytool", "-genkeypair", "-keystore", "fixture.jks", "-storepass", "fixture",
         "-keypass", "fixture", "-alias", "probe", "-keyalg", "RSA", "-validity", 90,
         "-dname", "CN=Disposable REMU fixture")
call("javac", "--release", "8", "-cp", jar, "-d", out, src / "MainActivity.java")
call(bt / "d8.bat", "--lib", jar, "--min-api", 28, "--output", out,
     "dev/remu/probe/MainActivity.class")
for version, abi in [(1, None), (2, None), (3, "arm64-v8a"), (3, "x86_64"), (3, "x86")]:
    name = abi or f"v{version}"
    call(bt / "aapt2.exe", "link", "-I", jar, "--manifest", src / "AndroidManifest.xml",
         "--version-code", version, "--version-name", name, "-o", "unsigned.apk")
    with ZipFile(out / "unsigned.apk", "a") as apk:
        apk.write(out / "classes.dex", "classes.dex")
        if abi:
            arch = "aarch64" if abi == "arm64-v8a" else ("i686" if abi == "x86" else abi)
            call(clang, "--target=" + arch + "-linux-android28", "-shared", "-fPIC",
                 src / "probe.c", "-o", "libprobe.so")
            apk.write(out / "libprobe.so", f"lib/{abi}/libprobe.so")
    call(bt / "zipalign.exe", "-f", "4", "unsigned.apk", "aligned.apk")
    call(bt / "apksigner.bat", "sign", "--ks", "fixture.jks", "--ks-pass",
         "pass:fixture", "--out", name + ".apk", "aligned.apk")
