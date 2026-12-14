"""Make Persian Markdown read right to left on GitHub.

GitHub picks each paragraph's direction from its first strong character, so a
Persian line that starts with a Latin word, a number or Markdown markup is laid
out left to right. This puts a RIGHT-TO-LEFT MARK (U+200F) at the start of every
Persian line, after any Markdown markers (heading, list, quote, table cell).

    python rtl.py FILE.md [...]      # rewrites the files in place
    python rtl.py - < in.md > out.md
    python rtl.py --check FILE.md [...]  # fails if a file needs fixing (for CI)

English lines (fewer than a third of the letters Persian), code blocks, HTML tags and table separators are
left alone, and running it twice changes nothing.
"""
import re
import sys

RLM = "\u200f"
PERSIAN = re.compile(r"[\u0600-\u06FF]")
MARKER = re.compile(r"^(\s*(?:#{1,6}\s+|>\s*|[-*+]\s+|[0-9]+[.)]\s+)*)(.*)$")


def persian(text):
    """A Persian line: at least a third of its letters are Persian (English lines that
    quote a Persian word or two stay left to right)."""
    fa = len(PERSIAN.findall(text))
    return fa > 0 and 3 * fa >= fa + len(re.findall(r"[A-Za-z]", text))


def fix_line(line):
    if not persian(line):
        return line
    stripped = line.lstrip()
    if stripped.startswith("<"):
        return line
    if stripped.startswith("|"):
        cells = line.split("|")
        out = []
        for cell in cells:
            if persian(cell) and not cell.strip().startswith(RLM):
                lead = len(cell) - len(cell.lstrip())
                cell = cell[:lead] + RLM + cell[lead:]
            out.append(cell)
        return "|".join(out)
    head, rest = MARKER.match(line).groups()
    if rest.startswith(RLM) or not rest:
        return line
    return head + RLM + rest


def fix(text):
    out, fence = [], False
    for line in text.split("\n"):
        if line.lstrip().startswith("```"):
            fence = not fence
            out.append(line)
            continue
        out.append(line if fence else fix_line(line))
    return "\n".join(out)


if __name__ == "__main__":
    if sys.argv[1:] == ["-"]:
        sys.stdout.write(fix(sys.stdin.read()))
    elif sys.argv[1:2] == ["--check"]:
        bad = [n for n in sys.argv[2:] if fix(open(n, encoding="utf-8").read()) != open(n, encoding="utf-8").read()]
        for n in bad:
            print(f"{n}: Persian lines need a right-to-left mark; run: python rtl.py {n}")
        sys.exit(1 if bad else 0)
    else:
        for name in sys.argv[1:]:
            with open(name, encoding="utf-8") as f:
                text = f.read()
            new = fix(text)
            if new != text:
                with open(name, "w", encoding="utf-8") as f:
                    f.write(new)
                print("fixed", name)
