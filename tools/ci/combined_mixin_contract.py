"""Executable design contract for author-combined, exact-build native mixin packs.

Developer reference model only: this is NOT the .hmod record format or a launcher
admission path. Its inputs are independently checked manifests, resolved
function keys, compiler-produced change inventories and measured artifact
digests. It neither loads code nor grants native-code consent.
"""
from collections import Counter
from dataclasses import asdict, dataclass, fields
from hashlib import sha256
import json
import re


# Native Rust SDK targets, not the stable ABI's Windows MSVC target.
TARGETS = {
    "x86_64-pc-windows-gnu": ("", ".dll"),
    "aarch64-pc-windows-gnullvm": ("", ".dll"),
    "x86_64-unknown-linux-gnu": ("lib", ".so"),
    "x86_64-apple-darwin": ("lib", ".dylib"),
    "aarch64-apple-darwin": ("lib", ".dylib"),
}


class Refused(ValueError):
    """No partial group can be installed after this failure."""


@dataclass(frozen=True)
class ExactBuild:
    revision: str
    target: str
    rust: str
    sdk_sha256: str
    side: str = "client"


@dataclass(frozen=True)
class Library:
    file: str
    sha256: str
    identity: str = ""


@dataclass(frozen=True)
class Member:
    id: str
    version: str
    source_sha256: str
    link: str
    library: Library
    # Actual linked libraries, in canonical ID order, not all manifest deps.
    links: tuple[tuple[str, str], ...] = ()
    # Canonical function keys from the compiler, including resolved loop owners.
    bodies: tuple[str, ...] = ()
    lines: tuple[str, ...] = ()
    support: tuple[Library, ...] = ()


@dataclass(frozen=True)
class Patch:
    library: Library
    bodies: tuple[str, ...]
    lines: tuple[str, ...]


@dataclass(frozen=True)
class Group:
    build: ExactBuild
    members: tuple[Member, ...]
    owner: str
    patch: Patch
    commitment: str


@dataclass(frozen=True)
class Offer:
    """The verified facts of one selected member's actual package.

    A source-less mod still supplies its author's committed source digest, but
    the binary digest is measured. Every member must refer to the same complete
    group commitment. 'patches' comes from its actual checked library records,
    not from the group's promise about what its members contain. 'present_links'
    is the current, independently resolved set of present code dependencies,
    not the keys in the recorded build. 'source' is actual source availability.
    """
    member: Member
    build: ExactBuild
    commitment: str
    present_links: tuple[str, ...]
    source: bool
    patches: tuple[Patch, ...] = ()
    enabled: bool = True


@dataclass(frozen=True)
class Outsider:
    id: str
    # None means the actual body replacements are not known (e.g. needs a compile).
    bodies: tuple[str, ...] | None
    lines: tuple[str, ...] = ()


@dataclass(frozen=True)
class Installation:
    support: tuple[Library, ...]
    mods: tuple[Library, ...]
    patch: Library


def require(ok, why):
    if not ok:
        raise Refused(why)


def digest(value, length=64):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{%d}" % length, value) is not None


def token(value):
    return bool(value) and not any(c.isspace() or ord(c) < 32 for c in value)


def mod_id(value):
    return (re.fullmatch(r"[a-z0-9_]{1,64}", value) is not None
            and value not in {"con", "prn", "aux", "nul"}
            and re.fullmatch(r"(?:com|lpt)[1-9]", value) is None)


def canonical_targets(targets):
    # The real compiler already canonicalizes function keys. Do not try to
    # replicate Rust's path/type normalization in this independent contract.
    return tuple(sorted(set(targets)))


def validate_targets(targets, context):
    require(targets == canonical_targets(targets)
            and all(t and not any(ord(c) < 32 for c in t) for t in targets),
            f"{context}: noncanonical function inventory")


def commitment(domain, value):
    # Versioned, explicit domain and compact deterministic JSON. JSON object
    # order is immaterial; member and dependency-array order is significant.
    payload = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("ascii")
    return sha256(domain.encode("ascii") + b"\0" + payload).hexdigest()


def validate_build(build):
    require(digest(build.revision, 40), "group has no exact game revision")
    require(build.target in TARGETS, "group has an unknown native SDK platform")
    require(token(build.rust) and digest(build.sdk_sha256), "group lacks exact Rust/SDK identity")
    require(build.side == "client", "combined-patch contract is client-only")


def validate_library(library, build, identity, context):
    _, suffix = TARGETS[build.target]
    require(re.fullmatch(r"[A-Za-z0-9_+.-]+", library.file) is not None
            and not library.file.startswith(".") and library.file.endswith(suffix),
            f"{context}: invalid platform library name")
    require(digest(library.sha256), f"{context}: invalid measured library digest")
    require(library.identity == identity, f"{context}: wrong library build identity")


def input_key(build, members):
    """A name chosen before output hashing; avoids a patch-name/hash cycle.

    The final group commitment separately binds every actual output digest.
    """
    return commitment("horizon-combined-mixin-name-v1", {
        "build": asdict(build),
        "members": [
            {"id": m.id, "version": m.version, "source_sha256": m.source_sha256,
             "dependencies": [id for id, _ in m.links]}
            for m in members
        ],
    })


def patch_crate(build, members):
    return "horizon_patch_group_" + input_key(build, members)


def patch_name(build, members):
    prefix, suffix = TARGETS[build.target]
    return prefix + patch_crate(build, members) + suffix


def group_commitment(build, members, owner, patch):
    return commitment("horizon-combined-mixin-group-v1", {
        "build": asdict(build), "members": [asdict(m) for m in members],
        "owner": owner, "patch": asdict(patch),
    })


def validate_group(group):
    build, members, owner, patch = group.build, group.members, group.owner, group.patch
    validate_build(build)
    require(len(members) >= 2, "combined group needs at least two members")
    require(owner == members[0].id, "combined patch owner must be the first resolved member")
    known = {}
    # Names compare case-insensitively, including on Linux, just like the
    # existing ready-made installer. Identical support libraries can coalesce.
    names = {}

    def reserve(library, role):
        key = library.file.lower()
        previous = names.get(key)
        if previous is not None:
            require(previous == (role, library.sha256, library.file) and role == "support",
                    f"duplicate/conflicting group library {library.file}")
        names[key] = (role, library.sha256, library.file)

    for member in members:
        require(mod_id(member.id) and member.id not in known, f"duplicate/invalid group member {member.id}")
        require(token(member.version) and digest(member.source_sha256) and digest(member.link),
                f"{member.id}: missing exact version/source/link identity")
        validate_library(member.library, build,
                         f"{build.revision} {member.id} {member.version} {build.rust}", member.id)
        links = dict(member.links)
        require(len(links) == len(member.links) and member.links == tuple(sorted(links.items())),
                f"{member.id}: duplicate or noncanonical dependency keys")
        for dependency, key in member.links:
            require(known.get(dependency) == key,
                    f"{member.id}: dependency {dependency} missing, out of order, or wrong build")
        validate_targets(member.bodies, member.id)
        validate_targets(member.lines, member.id)
        require(member.support == tuple(sorted(member.support, key=lambda lib: lib.file.lower())),
                f"{member.id}: noncanonical support library order")
        require(len({lib.file.lower() for lib in member.support}) == len(member.support),
                f"{member.id}: duplicate support library")
        reserve(member.library, "mod")
        for library in member.support:
            validate_library(library, build, "", member.id)
            reserve(library, "support")
        known[member.id] = member.link
    counts = Counter(t for member in members for t in member.bodies)
    require(any(count > 1 for count in counts.values()),
            "no shared changed body: use ordinary per-mod ready-made builds")
    bodies = canonical_targets(counts)
    # The actual patch inventory reports line-only functions separately from bodies.
    lines = canonical_targets(t for member in members for t in member.lines if t not in counts)
    require(patch.bodies == bodies, "combined patch does not contain the complete body union")
    require(patch.lines == lines, "combined patch does not contain the complete line-only union")
    require(patch.library.file == patch_name(build, members), "combined patch has the wrong group name")
    validate_library(patch.library, build,
                     f"{build.revision} {patch_crate(build, members)} 0 {build.rust}", owner)
    reserve(patch.library, "patch")
    require(group.commitment == group_commitment(build, members, owner, patch),
            "combined group record commitment differs from its contents")


def seal(build, members, patch):
    """Author-side reference: seal a complete set, never a partial output."""
    require(bool(members), "empty combined group")
    owner = members[0].id
    group = Group(build, members, owner, patch, group_commitment(build, members, owner, patch))
    validate_group(group)
    return group


def admit(group, current, offers, outsiders=()):
    """Strict prebuilt admission oracle, before installation or a compiler.

    'offers' is the selected group's real resolved order; the caller must
    independently establish it from manifests and dependency resolution.
    'outsiders' enumerates every other enabled native mod's verified change
    inventory. Unknown body classification cannot be accepted optimistically.
    """
    validate_group(group)
    require(current == group.build, "combined group was made for another exact game/SDK/platform/Rust/side")
    by_id = {offer.member.id: offer for offer in offers}
    require(len(by_id) == len(offers), "duplicate selected group member")
    expected = tuple(member.id for member in group.members)
    outsiders = tuple(outsiders)
    selected = set(expected) | {outsider.id for outsider in outsiders}
    extra = sorted(set(by_id) - set(expected))
    require(not extra, f"unexpected group members: {', '.join(extra)}")
    for member in group.members:
        offer = by_id.get(member.id)
        require(offer is not None and offer.enabled, f"missing or disabled group member {member.id}")
        require(offer.build == current, f"{member.id}: wrong exact game/SDK/platform/Rust/side")
        require(offer.commitment == group.commitment, f"{member.id}: different combined group commitment")
        changed = [field.name for field in fields(Member)
                   if getattr(member, field.name) != getattr(offer.member, field.name)]
        require(not changed, f"{member.id}: stale/mismatched {', '.join(changed)}")
        # Keep the committed artifact keys separate from the current resolver
        # facts, just as ready::choose does for ordinary ready-made builds.
        present = set(offer.present_links)
        require(offer.present_links == tuple(sorted(present)) and present <= selected
                and member.id not in present,
                f"{member.id}: inconsistent current resolved dependency set")
        linked = {dependency for dependency, _ in member.links}
        missing = sorted(linked - present)
        require(not missing,
                f"{member.id}: committed code dependencies no longer selected: {', '.join(missing)}")
        added = sorted(present - linked)
        require(not offer.source or not added,
                f"{member.id}: source build would link newly present dependencies: {', '.join(added)}")
        patches = (group.patch,) if group.owner == member.id else ()
        require(offer.patches == patches,
                f"{member.id}: combined patch missing, changed or owned by multiple members")
    require(tuple(offer.member.id for offer in offers) == expected, "combined group load order changed")

    occupied = set(expected)
    group_bodies = set(group.patch.bodies)
    for outsider in outsiders:
        require(mod_id(outsider.id) and outsider.id not in occupied,
                f"duplicate group/outsider mod {outsider.id}")
        occupied.add(outsider.id)
        require(outsider.bodies is not None, f"{outsider.id}: cannot prove body compatibility")
        validate_targets(outsider.bodies, outsider.id)
        validate_targets(outsider.lines, outsider.id)
        overlap = sorted(group_bodies.intersection(outsider.bodies))
        require(not overlap, f"{outsider.id}: changes combined group bodies {', '.join(overlap)}")

    support = {}
    for member in group.members:
        for library in member.support:
            support.setdefault(library.file.lower(), library)
    return Installation(tuple(support.values()), tuple(m.library for m in group.members), group.patch.library)


def variants(groups):
    """Reference check before author-side --add combines whole platform sets.

    Each slot is itself independently validated against its exact SDK. Across
    slots the same ordered mod identities and sources must be published. A
    rebuild of an existing slot must explicitly replace the *whole* group;
    accepting mixed versions of member packages is never an implicit update.
    """
    require(bool(groups), "no combined group variants")
    identity = tuple((m.id, m.version, m.source_sha256) for m in groups[0].members)
    slots = {}
    for group in groups:
        validate_group(group)
        require(tuple((m.id, m.version, m.source_sha256) for m in group.members) == identity,
                "combined variants differ in member order, version or source")
        slot = (group.build.revision, group.build.target)
        require(slot not in slots, "duplicate combined game/platform slot: replace the complete group explicitly")
        slots[slot] = group
    return slots
