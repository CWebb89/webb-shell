use crate::process::run_command;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const GENERATIONS_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Generation {
    pub generation: u64,
    pub date: String,
    pub nixos_version: String,
    pub kernel_version: String,
    pub configuration_revision: String,
    pub specialisations: Vec<String>,
    pub current: bool,
}

pub fn parse_generations(contents: &str) -> Result<Vec<Generation>, String> {
    let generations: Vec<Generation> =
        serde_json::from_str(contents).map_err(|error| error.to_string())?;

    Ok(generations)
}

pub async fn get_generations() -> Result<Vec<Generation>, String> {
    let raw = run_command(
        "nixos-rebuild",
        &["list-generations", "--json"],
        GENERATIONS_TIMEOUT,
    )
    .await?;

    parse_generations(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
    [
        {
            "generation": 38,
            "date": "2026-12-24 20:48:32",
            "nixosVersion": "26.11.20261223.a70507a",
            "kernelVersion": "6.18.70",
            "configurationRevision": "Unknown",
            "specialisations": [],
            "current": true
        },
        {
            "generation": 37,
            "date": "2026-12-24 19:02:44",
            "nixosVersion": "26.11.20261223.a70507a",
            "kernelVersion": "6.18.70",
            "configurationRevision": "Unknown",
            "specialisations": [],
            "current": false
        }
    ]
    "#;

    #[test]
    fn parses_empty_generations() {
        let generations = parse_generations("[]").unwrap();

        assert!(generations.is_empty());
    }

    #[test]
    fn parses_multiple_generations() {
        let generations = parse_generations(SAMPLE).unwrap();

        assert_eq!(generations.len(), 2);
    }

    #[test]
    fn parses_generation_fields() {
        let generations = parse_generations(SAMPLE).unwrap();

        let generation = &generations[0];

        assert_eq!(generation.generation, 38);
        assert_eq!(generation.date, "2026-12-24 20:48:32");
        assert_eq!(generation.nixos_version, "26.11.20261223.a70507a");
        assert_eq!(generation.kernel_version, "6.18.70");
        assert_eq!(generation.configuration_revision, "Unknown");
        assert!(generation.specialisations.is_empty());
    }

    #[test]
    fn identifies_current_generation() {
        let generations = parse_generations(SAMPLE).unwrap();

        assert!(generations[0].current);
        assert!(!generations[1].current);
    }

    #[test]
    fn preserves_generation_order() {
        let generations = parse_generations(SAMPLE).unwrap();

        assert_eq!(generations[0].generation, 38);
        assert_eq!(generations[1].generation, 37);
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(parse_generations("invalid").is_err());
    }

    #[test]
    fn rejects_json_object() {
        assert!(parse_generations("{}").is_err());
    }

    #[test]
    fn rejects_missing_fields() {
        assert!(parse_generations(r#"[{"generation": 38}]"#).is_err());
    }

    #[test]
    fn preserves_json_field_names() {
        let generations = parse_generations(SAMPLE).unwrap();

        let actual = serde_json::to_value(&generations).unwrap();

        let expected: serde_json::Value = serde_json::from_str(SAMPLE).unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn parses_specialisations() {
        let contents = SAMPLE.replace(
            r#""specialisations": []"#,
            r#""specialisations": ["gaming", "work"]"#,
        );

        let generations = parse_generations(&contents).unwrap();

        assert_eq!(generations[0].specialisations, vec!["gaming", "work"]);
    }
}
