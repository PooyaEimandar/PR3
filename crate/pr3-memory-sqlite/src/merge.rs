//! What becomes of a shared item when the paired device sends its copy, on plain numbers
//! and yes-or-no facts so that Verus can prove it (docs Sec. 12): `script/verus.sh`
//! checks this very file, for every input. `continuity.rs` reads the facts from the
//! database and does what this decides.
//!
//! What follows `ensures` is the rule, and changing one needs the owner's approval
//! (RFC-004, Sec. 14). Without Verus the attributes are left out of the build.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Who may write new versions of an item.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Owner {
    ThisDevice,
    Peer,
    /// A device paired before.
    Another,
}

/// One device's copy. An epoch begins when the item moves to the other device, and its
/// owner counts revisions within it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Version {
    pub deleted: bool,
    pub owner: Owner,
    pub epoch: u64,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Merge {
    /// The copy here stays: the other one is old, the same, or comes after a deletion.
    Keep,
    Install,
    /// The same version with something else in it.
    OtherContent,
    /// A newer version from a device that does not own the item.
    NotTheOwner,
}

/// `same` says whether both copies have the same owner and content. It counts only when
/// their versions are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(merge =>
    ensures
        merge is Install <==> installs(here, sent),
        merge is Keep <==> here.deleted || !sent.deleted && (
            is_newer(here, sent) || same_version(here, sent) && same),
        merge is OtherContent ==> same_version(here, sent) && !same,
))]
pub fn merge(here: Version, sent: Version, same: bool) -> Merge {
    if here.deleted {
        return Merge::Keep;
    }
    if sent.deleted {
        return Merge::Install;
    }
    if sent.epoch == here.epoch && sent.revision == here.revision {
        return if same {
            Merge::Keep
        } else {
            Merge::OtherContent
        };
    }
    if sent.epoch < here.epoch || (sent.epoch == here.epoch && sent.revision < here.revision) {
        return Merge::Keep;
    }
    let next = if sent.epoch == here.epoch {
        matches!(sent.owner, Owner::Peer)
    } else {
        // Moved here: the first revision of the next epoch.
        sent.epoch - here.epoch == 1
            && sent.revision == 1
            && matches!(sent.owner, Owner::ThisDevice)
    };
    if matches!(here.owner, Owner::Peer) && next {
        Merge::Install
    } else {
        Merge::NotTheOwner
    }
}

#[cfg(verus_keep_ghost)]
verus! {

pub open spec fn same_version(a: Version, b: Version) -> bool {
    a.epoch == b.epoch && a.revision == b.revision
}

pub open spec fn is_newer(a: Version, b: Version) -> bool {
    a.epoch > b.epoch || a.epoch == b.epoch && a.revision > b.revision
}

/// The only cases in which the copy here changes: the first deletion, from either device,
/// or a newer version from the peer that owns the item, which may also hand it over.
pub open spec fn installs(here: Version, sent: Version) -> bool {
    &&& !here.deleted
    &&& sent.deleted || {
        &&& here.owner is Peer
        &&& is_newer(sent, here)
        &&& {
            ||| sent.epoch == here.epoch && sent.owner is Peer
            ||| sent.epoch == here.epoch + 1 && sent.revision == 1 && sent.owner is ThisDevice
        }
    }
}

/// The copy here once `sent` has been dealt with.
pub open spec fn after(here: Version, sent: Version) -> Version {
    if installs(here, sent) { sent } else { here }
}

/// The copy here once everything in `sent` has been dealt with, in that order.
pub open spec fn after_all(here: Version, sent: Seq<Version>) -> Version
    decreases sent.len(),
{
    if sent.len() == 0 { here } else { after(after_all(here, sent.drop_last()), sent.last()) }
}

/// Whatever the other device sends, and in whatever order, a deleted item stays deleted.
proof fn a_deletion_is_final(here: Version, sent: Seq<Version>)
    requires
        here.deleted,
    ensures
        after_all(here, sent) == here,
    decreases sent.len(),
{
    if sent.len() > 0 {
        a_deletion_is_final(here, sent.drop_last());
    }
}

/// The peer may delete an item this device owns, but never change it.
proof fn only_the_owner_changes_an_item(here: Version, sent: Seq<Version>)
    requires
        !(here.owner is Peer),
    ensures
        after_all(here, sent) == here || after_all(here, sent).deleted,
    decreases sent.len(),
{
    if sent.len() > 0 {
        only_the_owner_changes_an_item(here, sent.drop_last());
    }
}

/// An item that is not deleted never goes back to an older version.
proof fn an_item_never_goes_back(here: Version, sent: Seq<Version>)
    ensures
        ({
            let end = after_all(here, sent);
            end == here || end.deleted || is_newer(end, here)
        }),
    decreases sent.len(),
{
    if sent.len() > 0 {
        an_item_never_goes_back(here, sent.drop_last());
    }
}

/// A page that arrives twice, because its acknowledgement was lost, changes nothing.
proof fn a_repeat_changes_nothing(here: Version, sent: Version)
    ensures
        after(after(here, sent), sent) == after(here, sent),
{
}

} // verus!
