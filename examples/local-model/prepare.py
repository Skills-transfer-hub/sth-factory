#!/usr/bin/env python3
"""Create a deliberately failing, disposable Git repository. No model calls."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    args = parser.parse_args()
    root = args.destination.absolute()
    if not shutil.which('git'):
        raise SystemExit('Install Git first.')
    root.mkdir(mode=0o700)
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith('GIT_')}
    env.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT='0')

    def git(*argv):
        subprocess.run(['git', '-c', 'core.hooksPath=', '-c', 'core.autocrlf=false',
                        '-c', 'user.name=Factory example', '-c', 'user.email=demo@example.invalid',
                        '-c', 'commit.gpgSign=false', *argv], cwd=root, env=env, check=True)

    git('init', '--quiet', '--initial-branch=main')
    files = ['prices.py', 'test_prices.py']
    for name in files:
        shutil.copyfile(Path(__file__).with_name(name), root / name)
    git('add', '--', *files)
    git('commit', '-qm', 'Fixture with a failing calculation')
    (root / 'note.txt').write_text('My untracked work\n', encoding='utf-8')
    print(root)


if __name__ == '__main__':
    main()
