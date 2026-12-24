//! Explicit ownership policy for a shortcut that happens to be named Hadal.
//! File names alone never grant permission to replace a user's shortcut.
#[derive(Copy,Clone,Debug,PartialEq,Eq)]
pub(super) enum Decision{Keep,Repair,Preserve}
pub(super) fn decision(same_target:bool,healthy:bool,legacy_shape:bool,managed:bool,recognized_stale:bool,no_arguments_or_hotkey:bool)->Decision{
    if !no_arguments_or_hotkey{return Decision::Preserve}
    if same_target {
        if healthy{return Decision::Keep}
        if managed||legacy_shape{return Decision::Repair}
    }
    // Installer-marked, now-missing Hadal target can be repaired. Never
    // steal a link pointing to a different *existing* installation.
    if managed&&recognized_stale{return Decision::Repair}
    Decision::Preserve
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn no_duplicate_for_healthy_target(){assert_eq!(decision(true,true,false,false,false,true),Decision::Keep)}
    #[test]fn repairs_old_installer_shape_and_managed_stale(){assert_eq!(decision(true,false,true,false,false,true),Decision::Repair);assert_eq!(decision(false,false,false,true,true,true),Decision::Repair)}
    #[test]fn preserves_unrelated_active_or_custom_links(){for flags in [(false,false,false,false,false,true),(false,false,false,true,false,true),(true,false,false,false,false,true),(true,true,true,true,true,false)]{let(a,b,c,d,e,f)=flags;assert_eq!(decision(a,b,c,d,e,f),Decision::Preserve)}}
}
