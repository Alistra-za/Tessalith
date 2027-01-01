# Version and schema rules

For whoever changes what Tessalith writes, adds a field, or makes a release commit. The changelog and release notes themselves: [DOCUMENTATION.md](../DOCUMENTATION.md) section 6.

## An output or a validation verdict changes
- The workspace version is the engine version, and it is part of every output's identity. Bump it only on purpose.
- An engine change that alters a type's output bytes or validation verdict sets that type's arm in `engine::manifest::encode_version` to the new engine version (Note DM).

## A field is added
- A new `Profile` field is `#[serde(default, skip_serializing_if = ...)]`. `encode_versions::builtin_profile_hashes_are_pinned` fails when a new field changes a built-in preset's profile hash, for sub-types whose `encode_version` arm was not bumped this release.
- After adding a code, shader or config field, regenerate the schemas with `sdc presets schema all --out schema --overwrite` and commit only real diffs.
- A `///` doc comment on an enum variant turns that schema into `oneOf`, so use `//` there. `schemas::a_unit_enum_is_never_written_as_one_of_in_a_committed_schema` checks the committed schemas (Note JT4).

A target id in a config or a batch event is a string. The built-ins are `cs` and `vanilla`. Opening that set of names and adding report fields keeps event schema 2 and result schema 1. The private command protocol and the executable resource move together to 3 (Note XE15). The base in `Profile` and the encode versions stay unchanged.

A shader id in a project, event or manifest is a string. A group uses the same field and automatic picks use the existing provenance string with the value `auto:group`. The optional `shader_name` in set events and status is for display. Keep event schema 2 and result schema 1. Move the private command protocol and the executable resource to 4 together because the older reader rejects the new provenance. Neither the profile nor any existing type's encoding or validation changes.

Map type ids are strings in projects, presets, profiles, manifests and events. Schemas check spelling and the installation supplies the definitions. Only a custom profile carries `type_sha256`, the SHA-256 of the original type file bytes. Built-in profile hashes and encode versions stay unchanged. Keep event schema 2 and result schema 1. The private command protocol and executable resource move together to 5 because older readers accept only built-in type ids.

## The release commit
1. Pick the version by semantic versioning (Note DM8): MAJOR breaks existing use, MINOR adds a backward-compatible feature, PATCH fixes a bug.
2. Set `RELEASED_ENGINE_VERSION` to the released version.
3. Put that version's CHANGELOG.md section into release shape.
4. Replace RELEASE-NOTES.md with that version's notes.
