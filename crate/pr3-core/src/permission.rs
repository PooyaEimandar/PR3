//! What an ability may touch (docs RFC-004), on plain yes-or-no facts so that Verus can
//! prove the rule (docs Sec. 12): `script/verus.sh` checks this very file, for every
//! input. [`crate::Core::use_ability`] gathers the facts and runs it.
//!
//! What follows `ensures` is the rule, and changing one needs the owner's approval
//! (RFC-004, Sec. 14). Without Verus the attributes are left out of the build.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// What an ability may touch beyond the chat. A tool needs some of them; the user agrees
/// to an ability's when adding it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, Default, PartialEq, Eq))]
pub struct Permissions {
    /// Read the files of the folder the user chose for it.
    pub workspace_read: bool,
    /// Change files in a copy of that folder.
    pub workspace_write: bool,
    /// Run programs, kept from the network and from other files.
    pub program_run: bool,
}

/// Whether `given` holds everything in `needed`.
#[cfg_attr(verus_keep_ghost, verus_spec(enough =>
    ensures
        enough <==> within(needed, given),
))]
pub fn covers(given: Permissions, needed: Permissions) -> bool {
    (given.workspace_read || !needed.workspace_read)
        && (given.workspace_write || !needed.workspace_write)
        && (given.program_run || !needed.program_run)
}

/// Whether an ability may use a tool that needs `needed`: the ability lists the tool, the
/// user agreed to everything the tool needs, and this version of PR3 still allows the
/// ability all of it.
#[cfg_attr(verus_keep_ghost, verus_spec(may =>
    ensures
        may <==> usable(listed, needed, agreed, allowed),
))]
pub fn may_use(
    listed: bool,
    needed: Permissions,
    agreed: Permissions,
    allowed: Permissions,
) -> bool {
    listed && covers(agreed, needed) && covers(allowed, needed)
}

#[cfg(verus_keep_ghost)]
verus! {

/// Nothing in `needed` is missing from `given`.
pub open spec fn within(needed: Permissions, given: Permissions) -> bool {
    &&& needed.workspace_read ==> given.workspace_read
    &&& needed.workspace_write ==> given.workspace_write
    &&& needed.program_run ==> given.program_run
}

/// The only case in which an ability's tool is offered to the model or run.
pub open spec fn usable(
    listed: bool,
    needed: Permissions,
    agreed: Permissions,
    allowed: Permissions,
) -> bool {
    &&& listed
    &&& within(needed, agreed)
    &&& within(needed, allowed)
}

/// A new version of PR3 that allows an ability less, or a user who agreed to less, never
/// lets a tool through that was refused.
proof fn fewer_permissions_never_allow_more(
    listed: bool,
    needed: Permissions,
    agreed: Permissions,
    allowed: Permissions,
    agreed_less: Permissions,
    allowed_less: Permissions,
)
    requires
        within(agreed_less, agreed),
        within(allowed_less, allowed),
    ensures
        usable(listed, needed, agreed_less, allowed_less)
            ==> usable(listed, needed, agreed, allowed),
{
}

/// What one side holds alone counts for nothing: a tool gets only what the user agreed to
/// and PR3 allows as well.
proof fn both_sides_have_to_agree(
    needed: Permissions,
    agreed: Permissions,
    allowed: Permissions,
)
    ensures
        usable(true, needed, agreed, allowed) ==> {
            &&& needed.workspace_read ==> agreed.workspace_read && allowed.workspace_read
            &&& needed.workspace_write ==> agreed.workspace_write && allowed.workspace_write
            &&& needed.program_run ==> agreed.program_run && allowed.program_run
        },
{
}

} // verus!
