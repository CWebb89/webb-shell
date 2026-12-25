use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
struct RawPackage {
    pname: String,
    version: String,

    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Package {
    pub attribute: String,
    pub name: String,
    pub version: String,
    pub description: String,
}

pub fn parse_search_results(contents: &str, query: &str) -> Result<Vec<Package>, String> {
    let raw: HashMap<String, RawPackage> =
        serde_json::from_str(contents).map_err(|error| error.to_string())?;

    let mut packages: Vec<Package> = raw
        .into_iter()
        .map(|(attribute, package)| Package {
            attribute: normalize_attribute(&attribute),
            name: package.pname,
            version: package.version,
            description: package.description.unwrap_or_default(),
        })
        .collect();

    let query = query.to_ascii_lowercase();

    packages.sort_by(|a, b| {
        package_rank(a, &query)
            .cmp(&package_rank(b, &query))
            .then_with(|| a.attribute.cmp(&b.attribute))
    });

    Ok(packages)
}

fn normalize_attribute(attribute: &str) -> String {
    if (attribute.starts_with("legacyPackages.") || attribute.starts_with("packages."))
        && let Some(value) = attribute.splitn(3, '.').nth(2)
    {
        return value.to_string();
    }

    attribute.to_string()
}

fn package_rank(package: &Package, query: &str) -> u8 {
    let attribute = package.attribute.to_ascii_lowercase();
    let name = package.name.to_ascii_lowercase();
    let leaf = attribute.rsplit('.').next().unwrap_or(&attribute);

    if attribute == query {
        0
    } else if leaf == query || name == query {
        1
    } else if attribute.starts_with(query) || leaf.starts_with(query) || name.starts_with(query) {
        2
    } else if attribute.contains(query) || name.contains(query) {
        3
    } else {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_legacy_attribute() {
        assert_eq!(
            normalize_attribute("legacyPackages.x86_64-linux.freecad"),
            "freecad"
        );
    }

    #[test]
    fn normalizes_package_attribute() {
        assert_eq!(normalize_attribute("packages.x86_64-linux.hello"), "hello");
    }

    #[test]
    fn preserves_nested_attribute() {
        assert_eq!(
            normalize_attribute("legacyPackages.x86_64-linux.python3Packages.numpy"),
            "python3Packages.numpy"
        );
    }

    #[test]
    fn preserves_plain_attribute() {
        assert_eq!(normalize_attribute("firefox"), "firefox");
    }

    #[test]
    fn parses_empty_results() {
        let packages = parse_search_results("{}", "hello").unwrap();

        assert!(packages.is_empty());
    }

    #[test]
    fn parses_package() {
        let contents = r#"
        {
            "legacyPackages.x86_64-linux.hello": {
                "pname": "hello",
                "version": "2.12",
                "description": "Hello World"
            }
        }
        "#;

        let packages = parse_search_results(contents, "hello").unwrap();

        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].attribute, "hello");
        assert_eq!(packages[0].name, "hello");
        assert_eq!(packages[0].version, "2.12");
        assert_eq!(packages[0].description, "Hello World");
    }

    #[test]
    fn handles_missing_description() {
        let contents = r#"
        {
            "packages.x86_64-linux.hello": {
                "pname": "hello",
                "version": "2.12"
            }
        }
        "#;

        let packages = parse_search_results(contents, "hello").unwrap();

        assert_eq!(packages[0].description, "");
    }

    #[test]
    fn handles_null_description() {
        let contents = r#"
        {
            "packages.x86_64-linux.hello": {
                "pname": "hello",
                "version": "2.12",
                "description": null
            }
        }
        "#;

        let packages = parse_search_results(contents, "hello").unwrap();

        assert_eq!(packages[0].description, "");
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(parse_search_results("invalid", "hello").is_err());
    }

    #[test]
    fn ranks_nested_exact_last_segment_before_unrelated_dotted_attributes() {
        let contents = r#"
        {
            "legacyPackages.x86_64-linux.python3Packages.numpy": {
                "pname": "numpy",
                "version": "2.0"
            },
            "legacyPackages.x86_64-linux.python3Packages.scipy": {
                "pname": "scipy",
                "version": "1.14"
            },
            "legacyPackages.x86_64-linux.numpy": {
                "pname": "numpy",
                "version": "2.0"
            },
            "legacyPackages.x86_64-linux.numpy-reference": {
                "pname": "numpy-reference",
                "version": "1.0"
            }
        }
        "#;
        let packages = parse_search_results(contents, "numpy").unwrap();
        assert_eq!(packages.len(), 4);
        assert_eq!(packages[0].attribute, "numpy");
        assert_eq!(packages[1].attribute, "python3Packages.numpy");
        assert_eq!(packages[2].attribute, "numpy-reference");
        assert_eq!(packages[3].attribute, "python3Packages.scipy");
    }

    #[test]
    fn keeps_all_valid_search_results_without_filtering() {
        let contents = r#"
        {
            "legacyPackages.x86_64-linux.hello": {
                "pname": "hello",
                "version": "1.0"
            },
            "legacyPackages.x86_64-linux.hello-world": {
                "pname": "hello-world",
                "version": "1.0"
            }
        }
        "#;
        let packages = parse_search_results(contents, "hello").unwrap();
        assert_eq!(packages.len(), 2);
    }

    #[test]
    fn ranks_exact_match_first() {
        let contents = r#"
        {
            "legacyPackages.x86_64-linux.freecad-qt6": {
                "pname": "freecad",
                "version": "1.1.4"
            },
            "legacyPackages.x86_64-linux.freecad": {
                "pname": "freecad",
                "version": "1.1.4"
            },
            "legacyPackages.x86_64-linux.python3Packages.freecad": {
                "pname": "freecad",
                "version": "1.1.4"
            }
        }
        "#;

        let packages = parse_search_results(contents, "freecad").unwrap();

        assert_eq!(packages[0].attribute, "freecad");
        assert_eq!(packages[1].attribute, "freecad-qt6");
        assert_eq!(packages[2].attribute, "python3Packages.freecad");
    }
}
