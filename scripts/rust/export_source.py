#!/usr/bin/env python3
"""Stage an independent Rust workspace from a reviewed list. Never copy Git history."""
import argparse
from pathlib import Path
import shutil
import tempfile

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = 'scripts/rust/release-files.txt'


def stage(root, output):
    root, output = root.resolve(), output.absolute()
    if output.exists() or output.is_symlink() or output.resolve().is_relative_to(root):
        raise ValueError('Specify a new directory outside the source checkout')
    names = (root / MANIFEST).read_text(encoding='utf-8').splitlines()
    if sorted(set(names)) != names or not names:
        raise ValueError('The source manifest must be sorted, unique and nonempty')
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        result = Path(tmp) / 'source'
        for name in names:
            relative = Path(name)
            if (not name or name != relative.as_posix() or relative.is_absolute() or
                    ':' in name or '\\' in name or '..' in relative.parts or
                    any(p.startswith('.') and p not in ('.github', '.gitignore', '.gitattributes')
                        for p in relative.parts)):
                raise ValueError(f'Unexpected path in release manifest: {name}')
            source = root
            for part in relative.parts:
                source = source / part
                if source.is_symlink():
                    raise ValueError(f'Refusing a link at {name}')
            if not source.is_file():
                raise ValueError(f'Expected a regular file: {name}')
            dest = result / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            with source.open('rb') as src, dest.open('xb') as dst:
                shutil.copyfileobj(src, dst)
            dest.chmod(0o644)
        result.rename(output)
    return len(names)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    count = stage(ROOT, args.output)
    print(f'{count} files in {args.output.resolve()}')


if __name__ == '__main__':
    main()
