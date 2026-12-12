# factorio-mod-downloader

Download Factorio mods and their dependencies from the re146 mirror.

## Usage

```
factorio-mod-downloader [INPUT...] [--output DIR] [--all-optionals] [--allow-conflict]
```

Inputs can be mod URLs, mod IDs, or paths to text/JSON list files; mixed formats are allowed in one run.

## Parameters

- `INPUT` (positional, repeatable): mod URL, mod ID, or path to a list file.
- `-o, --output DIR`: output directory for downloaded zips (default: `./mods`).
- `--all-optionals` (alias `--all`): also download optional/hidden/recommended dependencies, but only for explicitly provided input mods (not recursively). WARNING: Lot of mods may show some of older mods (1.1) as optionals, so use this wise. 
- `--allow-conflict`: skip conflict checks between mods.

## Notes

- A warning is printed when a selected release targets Factorio 1.x.
- Conflict checks run before downloading unless `--allow-conflict` is set.


## Input formats

- Mod URL: `https://mods.factorio.com/mod/bte-stargate`
- Mod ID: `Krastorio2`
- Text list file (`mods.txt`):
  ```
  # one per line
  Krastorio2
  https://mods.factorio.com/mod/FNEI
  ```
- JSON list file (`mods.json`):
  ```
  ["Krastorio2", "FNEI"]
  ```

Multiple mixed input formats are supported.


## Usage example

Downloads Krastorio2 with all required deps:
```
factorio-mod-downloader Krastorio2
```

Downloads Realistic Reactors with all required and optional deps:
```
factorio-mod-downloader RealisticReactors --all
```

factorio-mod-downloader Control your rods and Crastorio2:
```
factorio-mod-downloader https://mods.factorio.com/mod/control-your-rods/ Krastorio2
```