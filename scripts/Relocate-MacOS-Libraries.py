import ctypes
import re
import shutil
import subprocess
import sys
from pathlib import Path


def run(*arguments):
    return subprocess.check_output(arguments, text=True)


def system_library(value):
    return value.startswith(("/System/Library/", "/usr/lib/"))


def load_paths(library):
    commands = run("otool", "-l", library)
    return re.findall(r"^\s*cmd LC_RPATH\s*\n\s*cmdsize \d+\s*\n\s*path (.+) \(offset \d+\)", commands, re.M)


def dependencies(library):
    identity = run("otool", "-D", library).splitlines()[1:]
    for line in run("otool", "-L", library).splitlines()[1:]:
        name, _, _ = line.strip().rpartition(" (compatibility version ")
        if name and name not in identity:
            yield name


def locate(name, owner, prefix):
    if name.startswith("@loader_path/"):
        return (owner.parent / name.removeprefix("@loader_path/")).resolve(strict=True)
    if name.startswith("@rpath/"):
        filename = name.removeprefix("@rpath/")
        for root in load_paths(owner):
            root = root.replace("@loader_path", str(owner.parent), 1)
            path = Path(root) / filename
            if path.is_absolute() and path.is_file():
                return path.resolve()
        local = owner.parent / filename
        if local.is_file():
            return local.resolve()
        candidates = {path.resolve() for path in prefix.glob(f"opt/*/lib/{filename}")}
        if len(candidates) == 1:
            return candidates.pop()
    else:
        path = Path(name)
        if path.is_absolute() and path.is_file():
            return path.resolve()
    raise SystemExit(f"Could not resolve {name} linked by {owner}")


def relocate(runtime, frameworks, resources, prefix):
    pending = {"libmpv.2.dylib": runtime.resolve(strict=True)}
    included = {}
    formulae = set()
    cellar = prefix / "Cellar"
    ffmpeg = runtime.parent / "ffmpeg"
    while pending:
        output_name, source = pending.popitem()
        if included.get(output_name) == source:
            continue
        if output_name in included:
            raise SystemExit(f"Two libraries require the same package name: {output_name}")
        included[output_name] = source

        if source.is_relative_to(cellar):
            formula, version, *_ = source.relative_to(cellar).parts
            formulae.add((formula, version))
        if run("lipo", "-archs", source).strip() != "arm64":
            raise SystemExit(f"Expected an ARM64 library: {source}")
        copy = frameworks / output_name
        shutil.copyfile(source, copy)
        copy.chmod(0o755)
        changes = ["-id", f"@loader_path/{output_name}"]
        for dependency in dependencies(source):
            if system_library(dependency):
                continue
            if dependency.startswith("@rpath/libswift") and dependency.endswith(".dylib"):
                # Swift is supplied by the deployment OS. Resolve it in the
                # dyld shared cache before discarding Xcode's build-time rpath.
                system = f"/usr/lib/swift/{Path(dependency).name}"
                try:
                    ctypes.CDLL(system)
                except OSError as error:
                    raise SystemExit(f"macOS does not provide {system}: {error}") from error
                changes.extend(["-change", dependency, system])
                continue
            external = locate(dependency, source, prefix)
            if not external.is_relative_to(cellar) and not external.is_relative_to(ffmpeg):
                raise SystemExit(f"Unexpected package dependency: {external}")
            if external.is_relative_to(cellar) and external.relative_to(cellar).parts[0].startswith("ffmpeg"):
                raise SystemExit(f"Package must use the pinned LGPL FFmpeg libraries: {external}")
            name = Path(dependency).name
            if (previous := pending.get(name)) is not None and previous != external:
                raise SystemExit(f"Two dependencies require the same package name: {name}")
            pending[name] = external
            changes.extend(["-change", dependency, f"@loader_path/{name}"])
        for path in dict.fromkeys(load_paths(source)):
            changes.extend(["-delete_rpath", path])
        run("install_name_tool", *changes, copy)

    licenses = resources / "licenses"
    licenses.mkdir()
    versions = []
    for formula, version in sorted(formulae):
        versions.append(f"{formula} {version} https://formulae.brew.sh/formula/{formula}")
        keg = cellar / formula / version
        directory = licenses / formula
        directory.mkdir()
        for file in sorted(keg.iterdir()):
            if file.is_file() and file.name.upper().startswith(("LICENSE", "COPYING", "COPYRIGHT", "NOTICE")):
                shutil.copyfile(file, directory / file.name)
        for file in sorted((keg / ".brew").glob("*.rb")):
            shutil.copyfile(file, directory / file.name)
        receipt = keg / "INSTALL_RECEIPT.json"
        if receipt.is_file():
            shutil.copyfile(receipt, directory / receipt.name)
    (resources / "homebrew-libraries.txt").write_text("\n".join(versions) + "\n")

    for library in sorted(frameworks.glob("*.dylib")):
        for dependency in dependencies(library):
            if system_library(dependency):
                continue
            if not dependency.startswith("@loader_path/") or not (frameworks / Path(dependency).name).is_file():
                raise SystemExit(f"Package library {library.name} still requires {dependency}")
    print(f"Bundled {len(included)} ARM64 dylibs")


if __name__ == "__main__":
    relocate(*(Path(arg).resolve() for arg in sys.argv[1:]))
