"""Build labeled contact sheets from the private-desktop capture matrix."""

import argparse
import csv
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

SIZES = ("minimum", "narrow", "short", "default", "4k", "ultrawide")
CELL = (244, 148)
LABEL_WIDTH = 152
HEADER_HEIGHT = 72
LARGE_SIZES = {"4k": (3840, 2160), "ultrawide": (3440, 1440)}
LARGE_VIEWS = (
    ("jobs-large", "Jobs"), ("models", "Models"), ("pipelines", "Pipelines"),
    ("connect", "Connect"), ("settings", "Settings"),
)


def load_run(directory):
    with (directory / "sizes.csv").open(encoding="utf-8", newline="") as stream:
        return {(row["screen"], row["size"]): row for row in csv.DictReader(stream)}


def size_matches(row):
    return all(
        abs(int(row[axis]) - int(row[f"expected_{axis}"])) <= 2
        for axis in ("width", "height")
    )


def make_sheet(run, rows, output):
    screens = tuple(dict.fromkeys(screen for screen, _ in rows))
    if set(rows) != {(screen, size) for screen in screens for size in SIZES}:
        raise ValueError(f"{run.name} has an incomplete screenshot matrix")

    width = LABEL_WIDTH + CELL[0] * len(SIZES)
    height = HEADER_HEIGHT + CELL[1] * len(screens) + 4
    page = Image.new("RGB", (width, height), "#1b1e23")
    draw = ImageDraw.Draw(page)
    font = ImageFont.load_default(size=15)
    small = ImageFont.load_default(size=12)
    draw.text((14, 12), f"Render Bridge resize review  |  {run.name}", fill="#f7f8fa", font=font)

    for column, size in enumerate(SIZES):
        x = LABEL_WIDTH + column * CELL[0]
        draw.text((x + 10, 46), "4K" if size == "4k" else size.capitalize(), fill="#ffcb6b", font=font)
    for index, screen in enumerate(screens):
        y = HEADER_HEIGHT + index * CELL[1]
        draw.text((14, y + 7), screen, fill="#f7f8fa", font=font)
        for column, size in enumerate(SIZES):
            x = LABEL_WIDTH + column * CELL[0]
            row = rows[screen, size]
            draw.rectangle((x + 3, y + 2, x + CELL[0] - 3, y + CELL[1] - 2), fill="#2a2f37")
            with Image.open(run / f"{screen}-{size}.png") as source:
                preview = source.convert("RGB")
                preview.thumbnail((CELL[0] - 12, CELL[1] - 24), Image.Resampling.LANCZOS)
                page.paste(preview, (x + (CELL[0] - preview.width) // 2, y + 6))
            effective = float(row.get("effective_scale", row["scale"]))
            label = f"{row['width']} x {row['height']} px  |  {effective:.3g}x"
            if not size_matches(row):
                label += " (window limited)"
            draw.text((x + 9, y + CELL[1] - 17), label, fill="#d3d6dc", font=small)
    page.save(output / f"{run.name}.png", optimize=True)


def compare_large_windows(before, after, output):
    cell_width = 1460
    gap = 20
    header = 80
    row_label = 29
    font = ImageFont.load_default(size=24)
    for theme in ("dark", "light"):
        for size, resolution in LARGE_SIZES.items():
            cell_height = round(cell_width * resolution[1] / resolution[0])
            row_height = cell_height + row_label + gap
            width = 2 * cell_width + 3 * gap
            page = Image.new("RGB", (width, header + len(LARGE_VIEWS) * row_height), "#1b1e23")
            draw = ImageDraw.Draw(page)
            label = "4K" if size == "4k" else "Ultrawide"
            draw.text((gap, 12), f"{theme.capitalize()}  |  {label}  |  100% Windows display scale", fill="#f7f8fa", font=font)
            for column, (revision, directory) in enumerate((("Before", before), ("After", after))):
                x = gap + column * (cell_width + gap)
                run_dir = directory / f"{theme}-100"
                rows = load_run(run_dir)
                effective = {float(rows[view, size].get("effective_scale", rows[view, size]["scale"]))
                             for view, _ in LARGE_VIEWS}
                if len(effective) != 1:
                    raise ValueError(f"{revision} {theme} {label}: inconsistent UI scale")
                draw.text((x, 44), f"{revision}  |  {effective.pop():g}x UI scale", fill="#ffcb6b", font=font)
                for row, (view, title) in enumerate(LARGE_VIEWS):
                    y = header + row * row_height
                    draw.text((x, y), title, fill="#f7f8fa", font=font)
                    with Image.open(run_dir / f"{view}-{size}.png") as source:
                        if source.size != resolution:
                            raise ValueError(f"{revision} {theme} {view} {label}: expected {resolution}")
                        preview = source.convert("RGB").resize(
                            (cell_width, cell_height), Image.Resampling.LANCZOS,
                        )
                        page.paste(preview, (x, y + row_label))
            page.save(output / f"wide-{theme}-{size}.png", optimize=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--compare-wide", nargs=2, type=Path, metavar=("BEFORE", "AFTER"))
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    runs = [args.captures / f"{theme}-{dpi}" for theme in ("dark", "light")
            for dpi in (100, 125, 150, 200)]
    combined = []
    matrix = None
    for run in runs:
        rows = load_run(run)
        if matrix is not None and matrix != set(rows):
            raise ValueError(f"{run.name} has different cases from the other runs")
        matrix = set(rows)
        make_sheet(run, rows, args.output)
        combined.extend(dict(run=run.name, **row) for row in rows.values())

    with (args.output / "capture-sizes.csv").open("w", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(combined[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(combined)
    limited = sum(not size_matches(row) for row in combined)
    print(f"{len(combined)} frames in {len(runs)} sheets. {limited} cases had constrained sizes.")
    if args.compare_wide:
        compare_large_windows(*args.compare_wide, args.output)


if __name__ == "__main__":
    main()
