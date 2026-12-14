# What we found in D:\Program Files (x86)\DesignDoll\data\6.1.0.1\DesignDoll.exe

DesignDoll.exe is a program for Windows, built for x86 (32-bit). It looks like it was made with .NET (C#, F# or VB). It has no native symbol table, but its function names are kept in .NET metadata. This is a .NET assembly: use the .NET tools for readable C#-level results.

Evidence ev_96921a02713dd2795c35cda652ff3a0adce3d438c4945d9e39f944c4f71892d0.

```json
{
  "architecture": "x86",
  "bits": 32,
  "dotnet_arch": "x86",
  "entry_point": "0x667f22",
  "format": "pe",
  "format_name": "PE (Windows)",
  "kind": "executable",
  "libraries": [
    "mscoree.dll"
  ],
  "next_steps": [
    {
      "tool": "managed_assembly_show",
      "why": ".NET code decompiles far better as .NET than as machine code"
    },
    {
      "tool": "core_overview_show",
      "why": "a one-page summary: sections, imports, counts"
    },
    {
      "tool": "native_functions_list",
      "why": "every function we found"
    },
    {
      "tool": "native_strings_find",
      "why": "find text the program shows or uses"
    },
    {
      "tool": "native_function_study",
      "why": "a full dossier on one function (start with main or the entry point)"
    },
    {
      "tool": "core_feature_find",
      "why": "follow a word you see in the app to the code behind it"
    },
    {
      "tool": "native_pe_resources_list",
      "why": "icons, version information and the manifest"
    }
  ],
  "operating_system": "Windows",
  "plain_english": "DesignDoll.exe is a program for Windows, built for x86 (32-bit). It looks like it was made with .NET (C#, F# or VB). It has no native symbol table, but its function names are kept in .NET metadata. This is a .NET assembly: use the .NET tools for readable C#-level results.",
  "recommended_toolsets": [
    "core",
    "native",
    "managed",
    "formats"
  ],
  "stripped": false,
  "symbol_table_stripped": true,
  "toolchain_hints": [
    {
      "category": "runtime",
      "evidence": "CLR runtime header",
      "id": "dotnet",
      "label": ".NET (C#, F# or VB)",
      "strength": "strong"
    }
  ]
}
```

## Ghidra

Deep mode: Ghidra has analysed D:\Program Files (x86)\DesignDoll\data\6.1.0.1\DesignDoll.exe (0 min), so decompiling it is quick.

## Made with MonoGame / XNA

The giveaway: microsoft.xna.framework.dll.

## The game's own files

Folder: D:\Program Files (x86)\DesignDoll\data\6.1.0.1

- Textures and pictures: 21 files, 2.6 MB. For example:
  - Data\effect\Bronze.png
- Settings and scripts: 1 files, 0.0 MB. For example:
  - Data\ini\setting.ini

## How it looks running

capture/window.png is a picture of its window 15 seconds after it started: match its layout, colours and proportions.
capture/ui-tree.json lists the controls in its windows at that moment, in order (role, title, identifier, value, position and size in pixels): use it for the names, order and placement of its menus, buttons and fields.
