import hashlib
import os
import pathlib
import shutil
import stat
import subprocess
import sys
import tempfile


def digest(path):
    total = hashlib.sha256()
    with open(path, 'rb') as handle:
        while chunk := handle.read(1 << 20):
            total.update(chunk)
    return total.hexdigest()


def unpack(package, into):
    if package.suffix != '.deb':
        subprocess.run(['tar', '-xf', package, '-C', into], check=True)
        return into / 'ardia/lib/ardia'
    if shutil.which('dpkg-deb'):
        subprocess.run(['dpkg-deb', '-x', package, into], check=True)
    else:
        names = subprocess.run(['tar', '-tf', package], check=True, capture_output=True, text=True).stdout.split()
        member = next(name for name in names if name.startswith('data.tar'))
        read = subprocess.Popen(['tar', '-xOf', package, member], stdout=subprocess.PIPE)
        subprocess.run(['tar', '-xf', '-', '-C', into], stdin=read.stdout, check=True)
        if read.wait():
            raise SystemExit(f'could not read {package}')
    return into / 'usr/lib/ardia'


def entries(root):
    if not root.is_dir() or root.is_symlink():
        raise SystemExit(f'no app folder at {root}')
    found, modes = {}, {}
    for folder, folders, files in os.walk(root):
        for name in folders + files:
            path = pathlib.Path(folder, name)
            key = path.relative_to(root).as_posix()
            mode = path.lstat().st_mode
            if stat.S_ISLNK(mode):
                found[key] = f'link to {os.readlink(path)}'
            elif stat.S_ISREG(mode):
                found[key], modes[key] = digest(path), bool(mode & 0o111)
            elif stat.S_ISDIR(mode):
                found[key] = 'folder'
            else:
                found[key] = f'special {mode:o}'
    return found, modes


def main(cpu, deb, deb_sum, tarball, tarball_sum):
    deb, tarball = pathlib.Path(deb).resolve(), pathlib.Path(tarball).resolve()
    bad = False
    for path, want in ((deb, deb_sum), (tarball, tarball_sum)):
        got = digest(path)
        print(f'{cpu} | {path.name} | {got} | {"as given" if got == want else "NOT the given " + want}')
        bad |= got != want
    with tempfile.TemporaryDirectory() as one, tempfile.TemporaryDirectory() as two:
        (left, left_modes), (right, right_modes) = entries(unpack(deb, pathlib.Path(one))), entries(unpack(tarball, pathlib.Path(two)))
    names = sorted(left.keys() | right.keys())
    different = [name for name in names if left.get(name) != right.get(name)]
    for name in different[:40]:
        print(f'{cpu} | DIFFERENT | {name} | .deb {left.get(name, "missing")} | .tar.xz {right.get(name, "missing")}')
    count = [sum(1 for value in side.values() if value != 'folder') for side in (left, right)]
    print(f'{cpu} | {"DIFFERENT" if different else "same"} | {count[0]} files and links in the .deb, {count[1]} in the .tar.xz, {len(different)} different')
    executable = [name for name in left_modes if name in right_modes and left_modes[name] != right_modes[name]]
    print(f'{cpu} | executable in only one of them: {", ".join(executable[:10]) or "none"}')
    return 1 if bad or different else 0


if __name__ == '__main__':
    sys.exit(main(*sys.argv[1:]))
