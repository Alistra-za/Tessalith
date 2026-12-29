# Previews (2D and 3D)

For checking textures before you export: the 2D preview puts a texture's source beside the exact encode Export would write, and the 3D view shows a set on a mesh in Community Shaders' deferred renderer.

## Turn the preview on

Press **Preview** in the upper right corner of the centre. Press it again to turn it off. It is one switch for sets and textures, and Tessalith remembers it. <!-- D:RA7,RA12 -->

| You click | Preview off | Preview on |
|---|---|---|
| A set | Its slots, in the [set editor](GUI-Set-Editor.md) | The set on a mesh |
| A tile in the Textures column | The texture's settings | The source beside the encoded result, with the settings |
| A picture on a set's card | The set's slots | The mesh stays, and the texture's settings open in the settings window <!-- D:RA3 --> |
| The same picture with **Shift** | The texture's settings | As without **Shift** |
| The same picture with **Ctrl** | [Adds or removes the set](GUI-Bulk-and-Rename.md#selecting-several) | [Adds or removes the set](GUI-Bulk-and-Rename.md#selecting-several) |

- **On from the Textures column:** double-click a tile, or select it and press **Enter** or **Space**. The arrow keys then move from tile to tile, and the picture follows. <!-- D:RA10 -->
- **Off again:** press **Esc**, or double-click in a texture's picture.
- **Several textures selected:** you get the [bulk panel](GUI-Bulk-and-Rename.md#editing-them-together). **Enter** or **Space** opens one of them for a look, **Left** and **Right** step to the next, and closing it comes back to your selection. <!-- D:RA8,RH5 -->

The other preview keys are in the [GUI guide](GUI-Guide.md#all-shortcuts).

## Check a texture's encode

The texture's settings sit in a panel on the right of the picture; in a narrow window it starts as a **Settings** strip you click to open.

![The preview of an encoded texture.](../img/gui/Previews/preview-encoded.png)

![The preview of a normal map.](../img/gui/Previews/preview-normal.png)

- **What you see is what you get.** Each previewed mip is byte-identical to the same mip of the DDS Export writes.
- **Seams:** **Tile 3×3** (**T**) repeats the picture to check seams.
- **Size limit:** the preview encodes only mips up to 4096 px on the larger side, and lower if your GPU can't hold that; it says so.
- **BC6H, RGBA16F and DDS inputs:** a colour map in BC6H or RGBA16F looks as its BC7 form would, and **sRGB** / **UNORM** work on it as on BC7. Only real HDR is tone-mapped, with an exposure slider: a sky, or a float source with values above 1, such as a glow or an emissive. A DDS input previews as stored, with no source side; a BC6H or float one is tone-mapped, and a BC5 or RG8 one named as a normal map gets its blue rebuilt. BC2 and signed BC6H show "cannot be previewed". <!-- D:NC6,RV2 -->
- **No usable GPU:** a texture's preview says so, and a set has no **Preview** button and shows its slots. Deciding, editing and Export still work. <!-- D:RA1 -->

## See the set on a mesh (3D)

The 3D view renders with Direct3D 11 and the Community Shaders shader files built into Tessalith, so you can check a material close to the game before exporting. It uses Community Shaders 2.1.5 with default settings, whatever CS you run; your own CS settings or a newer CS can look different in game. <!-- D:GT4 -->

- **TruePBR settings…** beside the set's name opens a window you can move and resize, with the set's settings (the coat settings, the skin card, the PBR Landscape card, CS PBR records, the complex material card, whichever the set has). An edit there shows on the mesh right away.
- **One texture's settings:** click its picture on the set's card. They come first in that window, and the button is named after the texture, such as **eye.png settings…**, so you can close the window and come back to it. A click on the card beside its pictures goes back to the set's settings. <!-- D:RA5,RA13 -->
- **Encoded or Source:** *Encoded (exact export)* shows the bytes Export would write; *Source (faster, no compression)* shows the prepared source.
- **Mesh:** *Auto* picks a scanned mesh that uses the diffuse, loose files before BSA ones; or choose a built-in shape (Sphere, Plane, Cube, Material ball).
- **Copy image** (**Ctrl+Shift+C**) copies the last frame at the size it was rendered.
- **Material object layer:** a set with CS PBR records can draw the snow or ash layer; see [CS PBR records](PBR-Landscape.md#cs-pbr-records).
- The **Meshes** view has the same panel ([Mod scanning](Mod-Scanning.md)).

## Move the camera and light

- Drag to orbit, scroll to zoom, middle-drag or Shift+drag to pan. Double-click or **Home** recentres.
- **Shift+right-drag turns the sun** around the model; an HDRI background turns with it. **Reset view** in **View ▾** puts the lights, background and camera back to their defaults. Its **Background**: *Solid* is a flat colour. *Gradient* is black from the middle of the view up, fading to a warm grey at the bottom, with a floor of that grey under the model that shows the sun's and the point light's shadows. *HDRI file…* loads your own Radiance `.hdr` (twice as wide as high, 64 to 4096 pixels wide, no infinite or NaN values) as the background and the ambient light, and **Change…** picks another; the file is remembered for both 3D panels. A refused file says why and the previous background stays. Without a file, shiny surfaces reflect a soft environment built from the scene's ambient light.
- **Debug view** (**V** steps through): *Lit* is the normal Community Shaders render; *Albedo*, *Normals*, *Roughness*, *Metallic* and *AO* show one channel. They are offered only when a shape has that channel; the hover names a stand-in (non-PBR roughness as 1 − specular mask, vertex AO).
- **Accurate (deferred)** is on by default: opaque shapes draw through Community Shaders' own deferred pass, as in game. If it can't run, the view falls back to forward and a notice says why.
- **Effects** is on by default: particles and shapes with an effect shader (smoke, haze, glow, flame) are drawn. Turn it off to see the surface behind them. A debug view and **Show only this shape** in the NIF editor leave them out.
- **Collision** draws what the game's physics has in the mesh over the model, faint where the model covers it. It is off when Tessalith starts. <!-- D:KW2 -->

  | Colour | What moves it |
  |---|---|
  | Blue | Nothing: walls, furniture |
  | Orange | A moving part of the mesh: a door, a trap |
  | Green | Physics: weapons, clutter |
  | Purple | It is a trigger: things pass through |

  Press **Play** in the NIF editor to see whether the collision of a door goes with it. Blue collision stays where it is while the door opens.
- **Missing textures** draw in solid magenta (colour slots only; a missing normal, glow, specular or RMAOS map draws neutral) and are listed above the frame, with *Open in Textures* for a path in the open folder. In a NIF edit's **Source** view, a path that no mod ships but PGPatcher's JSON replaces at run time is not listed as missing: one grey line says so, and **In game** shows the replacement.

## What the 3D view assumes

- **The PGPatcher simulation** needs the `cs` target and a PBR set. Other sets show their plain textures.
- **A real mesh needs a scan** ([Mod scanning](Mod-Scanning.md)). "No scanned mesh uses this diffuse" means the scan found none. Meshes from Skyrim LE aren't drawn, and a built-in shape can't match an entry's match keys, so it shows plain textures.
- **Your JSON wins** over other mods' PGPatcher configs.
- **A BC5 or RG8 normal** shows with its blue rebuilt in a PBR or Advanced Skin set, as [Community Shaders 2.1.0 and newer](Texture-Types.md#formats-and-mips) does. If a shape of the mesh reads the same normal through a shader that doesn't rebuild it, every shape shows it as stored, which looks too dark. <!-- D:PB8 -->
- **Large textures** are previewed at a capped size ("Preview at N px, export writes full size").
- **A skin's `.csskin.json`** (Community Shaders' Advanced Skin) is read from the scanned mods, loose or in a BSA, for a face or body shape: its values, and its `controls`, `wet` and `detail` textures. A map you pick on the skin card wins over it. With such a file, a `controls` or `wet` map it does not name is not used; without one, or with a faulty one, the preview looks for `_rfaos` and `_wet` textures by name. Where no file names a `detail` map, it takes your installed [Community Shaders' own](Mod-Scanning.md#shape-cards). A file with an error is ignored, with the reason listed. A file added or exported since the last scan needs a new scan. <!-- D:ON,OT1 -->
- **Subsurface Scattering** softens the light on heads and bodies, with Community Shaders' default settings. It is only a few tenths of a millimetre wide, so zoom in on a face to see it.
- **Moving parts stand still,** as the mesh stores them, until you press **Play** in the NIF editor ([NIF animation](GUI-NIF-Animation.md)).
- **Particles stand still** until you press **Play** in the NIF editor ([NIF animation](GUI-NIF-Animation.md)). They look like the game's, but not frame for frame, because the game's random numbers aren't known. Ribbon-like trails aren't drawn. In a mesh with clips, such as a spell, you see the clip with the most particles.
- **Effect shapes stand still** as the mesh stores them.
- **Hidden shapes aren't drawn** (a shape with the *Hidden* flag, or below a node with it), as in game. A note names the shape.
- **Heat haze isn't drawn** (a shape with the *Refraction* flag): in game it only bends what is behind it. A note names the shape.
- **These Community Shaders features are off:** Light Limit Fix, Skylighting, Screen-Space Shadows, Image-Based Lighting, Physical Sky, Wetness, Cloud Shadows, terrain effects, water, fog, Volumetric Shadows.
- **PBR grass** is drawn with the object PBR shader, so it can look different from in game ([PBR grass](PBR-Landscape.md#pbr-grass)). The exported files aren't affected.
