#!/usr/bin/env python3
"""Checks the shape of the Blood code, and of the JavaScript it holds, the same way every time.

    python3 .github/scripts/lint.py [FILE.blood ...]    (every tracked .blood file when none is named)

- A file has at most 400 lines, not counting blank lines and comments, and a folder at most 8 .blood files.
- A file holds at most one program in a raw string (a const of more than 20 lines).
- A function has at most 70 lines, not counting blank lines and comments.
- Blank lines: one around each block and each run of guards, none just inside braces, never two in a row.
"""
import re, subprocess, sys
from collections import Counter
from pathlib import Path

FILE_LINES, FOLDER_FILES, FUNCTION_LINES, PROGRAM_LINES = 400, 8, 70, 20
BLOCK = {"blood": re.compile(r"(if|for|while|match|loop)\b"), "js": re.compile(r"(if|for|while|switch|try|do)\b")}
GUARD = {
    "blood": re.compile(r"if\b.*\{\s*(return|continue|break|fail)\b.*\}$"),
    "js": re.compile(r"if\s*\(.*\)\s*(\{\s*)?(return|continue|break|throw)\b.*$"),
}
FUNCTION = {
    "blood": re.compile(r"(pub\s+)?fn\s+\w+"),
    "js": re.compile(r".*(\bfunction\b.*|=>\s*)\{$|(async\s+)?(?!(if|for|while|switch|catch)\b)[A-Za-z_$][\w$]*\s*\(.*\)\s*\{$"),
}
RAW = re.compile(r'r(#+)"')


def indent(text): return len(text) - len(text.lstrip(" "))


def comment(text): return text.lstrip().startswith(("//", "/*", "*"))


def opens(text): return text.rstrip().endswith(("{", "(", "[", ":", "=>"))


def closes(text): return text.lstrip().startswith(("}", ")", "]", "case ", "default:"))


def split(lines):
    """The Blood lines, and each raw string of more than one line: (const name, first line number, lines)."""
    code, strings, i = [], [], 0
    while i < len(lines):
        text, number = lines[i], i + 1
        found = RAW.search(text)
        end = '"' + found.group(1) if found else None
        if not found or end in text[found.end():]:
            code.append((number, text))
            i += 1
            continue
        name = re.match(r"\s*(?:pub\s+)?const\s+([A-Z_]+)\s*:", text)
        code.append((number, text))
        j = i + 1
        while j < len(lines) and end not in lines[j]: j += 1
        strings.append((name and name.group(1), number + 1, list(enumerate(lines[i + 1:j], number + 1))))
        i = j + 1
    return code, strings


def end_of(lines, at):
    """Where the braces opened at lines[at] close, at the same indent; None when it is all on one line."""
    depth = indent(lines[at][1])
    for k in range(at + 1, len(lines)):
        text = lines[k][1]
        if not text.strip(): continue
        if indent(text) < depth or (indent(text) == depth and not text.lstrip().startswith(("}", ")"))): return None
        if indent(text) == depth and text.lstrip().startswith("}"):
            if text.rstrip().endswith("{"): continue
            return k
    return None


def spaced(lines, at, step):
    """Whether lines[at] has room on one side: a blank, the edge of a scope, or a guard beside a guard."""
    k = at + step
    while 0 <= k < len(lines) and step < 0 and comment(lines[k][1]): k += step
    if not 0 <= k < len(lines): return True
    text = lines[k][1]
    return not text.strip() or (opens(text) if step < 0 else closes(text))


def blanks(lines, language):
    said, guards = [], [bool(GUARD[language].match(t.strip())) for _, t in lines]
    for k, (number, text) in enumerate(lines):
        if text.strip():
            continue
        if k and not lines[k - 1][1].strip(): said.append((number, "two blank lines in a row"))
        elif k and lines[k - 1][1].rstrip().endswith(("{", "(", "[")): said.append((number, "blank line just inside an opening brace"))
        elif k + 1 < len(lines) and lines[k + 1][1].lstrip().startswith(("}", ")", "]")): said.append((number, "blank line just before a closing brace"))
    for k, (number, text) in enumerate(lines):
        if guards[k]:
            if not (k and guards[k - 1]) and not spaced(lines, k, -1): said.append((number, "no blank line before the guard"))
            if not (k + 1 < len(lines) and guards[k + 1]) and not spaced(lines, k, 1): said.append((number, "no blank line after the guard"))
            continue
        if not BLOCK[language].match(text.strip()) or (end := end_of(lines, k)) is None: continue
        if k and lines[k - 1][1].rstrip().endswith(",") or lines[end][1].rstrip().endswith((",", ")")): continue
        if not spaced(lines, k, -1): said.append((number, "no blank line before the block"))
        if not spaced(lines, end, 1): said.append((lines[end][0], "no blank line after the block"))
    return said


def functions(lines, language):
    said = []
    for k, (number, text) in enumerate(lines):
        if not FUNCTION[language].match(text.strip()) or (end := end_of(lines, k)) is None: continue
        length = sum(1 for _, t in lines[k:end + 1] if t.strip() and not comment(t))
        if length > FUNCTION_LINES: said.append((number, f"function of {length} lines, over {FUNCTION_LINES}"))
    return said


def check(path):
    lines = Path(path).read_text().split("\n")
    if lines[-1] == "": lines.pop()
    length = sum(1 for t in lines if t.strip() and not comment(t))
    said = [(len(lines), f"{length} lines, over {FILE_LINES}")] if length > FILE_LINES else []
    code, strings = split(lines)
    said += blanks(code, "blood") + functions(code, "blood")
    programs = [s for s in strings if s[0] and len(s[2]) > PROGRAM_LINES]
    if len(programs) > 1: said.append((programs[1][1] - 1, f"{len(programs)} programs in raw strings, over 1"))
    for _, _, body in strings:
        if re.search(r"=>|\bconst\b|\bimport\b", "\n".join(t for _, t in body)): said += blanks(body, "js") + functions(body, "js")
    return [f"{path}:{number}: {message}" for number, message in sorted(said)]


def main(paths):
    tracked = [p for p in subprocess.run(["git", "ls-files", "*.blood"], capture_output=True, text=True).stdout.split() if not p.startswith("out/")]
    paths = paths or tracked
    said = [line for path in paths for line in check(path)]
    per_folder = Counter(str(Path(p).parent) for p in tracked + [p for p in paths if p not in tracked])
    for folder in sorted({str(Path(p).parent) for p in paths}):
        if per_folder[folder] > FOLDER_FILES: said.append(f"{folder}/: {per_folder[folder]} .blood files, over {FOLDER_FILES}")
    print("\n".join(said)) if said else None
    return 1 if said else 0


if __name__ == "__main__":
    sys.exit(main([p.removeprefix("./") for p in sys.argv[1:]]))
