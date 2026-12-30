//! Abilities (docs RFC-004): one kind of work the user adds to PR3. Its tools ship with
//! PR3 and stay off. A session gets them only while it uses the ability, and then it has
//! the tools the ability lists and no others, so a chat without one is never changed.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::permission::{Permissions, may_use};
use crate::tools::ToolRegistry;
use crate::types::ToolSpec;

/// An ability as a session uses it.
#[derive(Debug, Clone, Copy)]
pub struct Ability<'a, S> {
    /// Every tool the model may call, by name.
    pub tools: &'a [S],
    /// What the user agreed to when adding it.
    pub agreed: Permissions,
    /// What this version of PR3 allows it. Less than `agreed` once PR3 takes some back.
    pub allowed: Permissions,
}

impl Permissions {
    /// A permission's name in an ability's manifest and in
    /// [`ToolSpec::required_capabilities`].
    const NAMES: [&'static str; 3] = ["workspace.read", "workspace.write", "program.run"];

    /// The permissions `names` lists, or the first name that is none of them.
    pub fn parse<S: AsRef<str>>(names: &[S]) -> Result<Self, String> {
        let mut found = Self::default();
        for name in names {
            match name.as_ref() {
                "workspace.read" => found.workspace_read = true,
                "workspace.write" => found.workspace_write = true,
                "program.run" => found.program_run = true,
                other => return Err(other.to_string()),
            }
        }
        Ok(found)
    }

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        let held = [self.workspace_read, self.workspace_write, self.program_run];
        Self::NAMES
            .into_iter()
            .zip(held)
            .filter_map(|(name, held)| held.then_some(name))
    }
}

impl ToolRegistry {
    /// The tools `ability` gives a session, sorted by name, or why it cannot be used. One
    /// tool it may not have refuses the whole ability: running it with a part missing
    /// would do its work badly without saying why.
    pub(crate) fn for_ability<S: AsRef<str>>(
        &self,
        ability: &Ability<'_, S>,
    ) -> Result<Vec<ToolSpec>, String> {
        if ability.tools.is_empty() {
            return Err("it names no tools".to_string());
        }
        let mut specs: Vec<ToolSpec> = Vec::with_capacity(ability.tools.len());
        for name in ability.tools {
            let name = name.as_ref();
            let (spec, needed) = self
                .find(name)
                .ok_or_else(|| format!("it has no tool '{name}'"))?;
            // PR3 checks answers from the web and from documents on paths of their own,
            // which an ability's turn does not take.
            if needed.is_none() && spec.untrusted_output {
                return Err(format!(
                    "'{name}' brings in outside text, which PR3 checks outside abilities"
                ));
            }
            let needed = needed.unwrap_or_default();
            if !may_use(true, needed, ability.agreed, ability.allowed) {
                let needs: Vec<&str> = needed.names().collect();
                return Err(format!(
                    "'{name}' needs {}, which it does not have",
                    needs.join(" and ")
                ));
            }
            match specs.binary_search_by(|s| s.name.as_str().cmp(name)) {
                Ok(_) => return Err(format!("it lists '{name}' twice")),
                Err(at) => specs.insert(at, spec.clone()),
            }
        }
        Ok(specs)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::permission::covers;

    const ALL: Permissions = Permissions {
        workspace_read: true,
        workspace_write: true,
        program_run: true,
    };

    fn tool(name: &str, needs: &[&str], untrusted_output: bool) -> ToolSpec {
        ToolSpec {
            name: name.to_string(),
            description: String::new(),
            parameters: r#"{"type":"object"}"#.to_string(),
            requires_confirmation: false,
            read_only: false,
            untrusted_output,
            required_capabilities: needs.iter().map(ToString::to_string).collect(),
        }
    }

    fn registry() -> ToolRegistry {
        let mut r = ToolRegistry::default();
        r.register(tool("calculate", &[], false)).unwrap();
        r.register(tool("read_web_page", &[], true)).unwrap();
        r.register_for_abilities(tool("read_file", &["workspace.read"], true))
            .unwrap();
        r.register_for_abilities(tool("run_check", &["workspace.read", "program.run"], true))
            .unwrap();
        r
    }

    fn names(tools: &[&str], agreed: &[&str], allowed: &[&str]) -> Result<Vec<String>, String> {
        registry()
            .for_ability(&Ability {
                tools,
                agreed: Permissions::parse(agreed).unwrap(),
                allowed: Permissions::parse(allowed).unwrap(),
            })
            .map(|specs| specs.into_iter().map(|s| s.name).collect())
    }

    /// A permission that parses but that the rule forgets would be given to everyone.
    #[test]
    fn every_permission_has_a_name_and_counts_in_the_rule() {
        assert_eq!(Permissions::parse(&Permissions::NAMES).unwrap(), ALL);
        assert!(ALL.names().eq(Permissions::NAMES));
        for name in Permissions::NAMES {
            let one = Permissions::parse(&[name]).unwrap();
            assert!(one.names().eq([name]));
            assert!(!covers(Permissions::default(), one), "{name}");
            let others: Vec<&str> = Permissions::NAMES
                .into_iter()
                .filter(|n| *n != name)
                .collect();
            assert!(
                !covers(Permissions::parse(&others).unwrap(), one),
                "{name} is covered by the others"
            );
        }
        for unknown in ["workspace", "Workspace.Read", "mail.send", "", "*"] {
            assert_eq!(Permissions::parse(&[unknown]), Err(unknown.to_string()));
        }
    }

    #[test]
    fn an_ability_gets_the_tools_it_lists_and_no_others() {
        let all = &Permissions::NAMES;
        assert_eq!(
            names(&["run_check", "calculate"], all, all).unwrap(),
            ["calculate", "run_check"]
        );
    }

    #[test]
    fn a_tool_needs_both_the_users_yes_and_this_version_of_pr3() {
        let all = &Permissions::NAMES;
        let less = &["workspace.read"];
        assert!(names(&["read_file"], less, less).is_ok());
        for (agreed, allowed) in [(&less[..], &all[..]), (&all[..], &less[..])] {
            let refused = names(&["read_file", "run_check"], agreed, allowed).unwrap_err();
            assert!(refused.contains("'run_check'"), "{refused}");
            assert!(refused.contains("program.run"), "{refused}");
        }
    }

    #[test]
    fn an_ability_that_cannot_have_all_its_tools_is_refused_whole() {
        let all = &Permissions::NAMES;
        for (tools, why) in [
            (&[][..], "names no tools"),
            (&["read_file", "erase_disk"][..], "no tool 'erase_disk'"),
            (&["read_file", "read_web_page"][..], "outside abilities"),
            (&["read_file", "read_file"][..], "twice"),
        ] {
            let refused = names(tools, all, all).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
    }

    #[test]
    fn a_tool_with_an_unknown_permission_is_never_registered() {
        let mut r = registry();
        let refused = r
            .register_for_abilities(tool("send_all", &["mail.send"], false))
            .unwrap_err();
        assert!(alloc::format!("{refused}").contains("mail.send"));
        // Nor can one name stand for a base tool and an ability's.
        assert!(
            r.register_for_abilities(tool("calculate", &[], false))
                .is_err()
        );
        assert!(r.register(tool("read_file", &[], false)).is_err());
    }
}
