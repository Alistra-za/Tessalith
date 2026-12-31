Tessalith
=========

Tessalith converts a folder of source images (PNG, TGA, TIFF, EXR, PSD) to
DDS for Skyrim SE/AE. It works out what each file is from its name, groups
files into material sets, packs loose maps into Skyrim's layouts, builds
the mips and picks the format and colour tag.

Back up your mod folders before you convert in place.

Files
-----
  tessalith.exe   the GUI
  sdc.exe         the command line (same engine, same sdc.toml)
  CHANGELOG.md, LICENSE, LICENSES\, THIRD_PARTY_NOTICES.md,
  THIRD_PARTY_LICENSES.md

Requirements
------------
  - Windows 10 or 11, x64.
  - A graphics card for the GUI's preview windows. The CLI needs none.
  - Nothing to install: unzip anywhere and run.

Start
-----
  GUI:  double-click tessalith.exe, then Open folder, pick the Mode, settle
        any amber-bordered texture, Export.
  CLI:  keep both programs together. From this folder in PowerShell,
        replace textures with your project folder.
          .\sdc status textures
          .\sdc export textures -o out --dry-run
        Answer any questions, then write the DDS and JSON files.
          .\sdc export textures -o out
        For one DDS per image without a project, use
          .\sdc export --manual Pictures -o DDS

SmartScreen
The exes are code-signed. Windows SmartScreen may still warn on first run.
The exes are not code-signed, so Windows SmartScreen may warn on first run.
Click "More info", then "Run anyway".

Help
----
  Documentation and bug reports:
    https://github.com/Alistra-za/Tessalith
    Wiki pages: Getting-Started, Troubleshooting, CLI-Reference
  If the GUI crashes, attach the newest file in
    %LOCALAPPDATA%\sdc\logs\
  to your report.

Licence
-------
GPL-3.0-or-later. See LICENSE. Third-party licences: THIRD_PARTY_NOTICES.md
and LICENSES\.
