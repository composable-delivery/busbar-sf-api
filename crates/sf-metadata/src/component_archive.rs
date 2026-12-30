//! [`ComponentArchive`]: a deploy archive written from typed metadata components.
//!
//! The archive is built in memory and needs no client. Each component is a value of a type
//! `busbar-sf-types` generates, written as Metadata API XML by that crate's writer
//! ([`XmlSerializable::to_metadata_xml`]) at the path its registry of metadata types gives:
//! the type's directory, the component's `fullName` and the type's file suffix. The manifest,
//! `package.xml`, is the generated [`Package`] written by the same writer.
//!
//! The registry type of a component is the one its type's descriptor names
//! ([`registry::type_of`]). For most types that is the type of the same name. A type of org
//! settings, such as `SecuritySettings`, is under the registry type `Settings`, and its one
//! component is named by the descriptor
//! ([`TypeDescriptor::settings_member`]): the file is `settings/Security.settings`, and the
//! manifest lists the member `Security` of the type `Settings`.
//!
//! Only a type whose component is one XML file is written. A type that needs more, or whose
//! descriptor names no registry type, is refused with [`ErrorKind::UnsupportedComponent`]:
//!
//! | [`UnsupportedReason`] | Refused types | Examples |
//! |---|---|---|
//! | `Unregistered` | types whose descriptor names no type of the registry | |
//! | `ContentFile` | types with content files beside the metadata file | `ApexClass`, `StaticResource`, `LightningComponentBundle` |
//! | `Child` | types written inside their parent's file | `CustomField`, `CustomLabel` |
//! | `InSubdirectory` | types whose files are in subdirectories of the type's directory | `Report`, `Dashboard`, `Territory2Model` |
//! | `Folder` | folder types | `ReportFolder` |
//! | `OtherFileLayout` | types the registry gives a file layout this crate does not know: the adapters `computeApp`, `d360` and `enrichment` | `ComputeApp`, `DataStream`, `DataModelObject` |
//!
//! The `fullName` is written as it is given, in the file's name and in the manifest, and is
//! never encoded or decoded here. An org validates a page layout named with spaces and
//! parentheses that way, and validates one named in the percent-encoded form a retrieved
//! archive has (`%28`, `%29`) as well. Names are compared as they are given too: two
//! spellings of one name are two components to the archive.
//!
//! # Examples
//!
//! ```
//! use busbar_sf_metadata::ComponentArchive;
//! use busbar_sf_types::metadata::integration::RemoteSiteSetting;
//!
//! # fn main() -> Result<(), busbar_sf_metadata::Error> {
//! let site = RemoteSiteSetting {
//!     full_name: Some("Billing".to_string()),
//!     is_active: true,
//!     url: "https://billing.example.com".to_string(),
//!     ..RemoteSiteSetting::default()
//! };
//!
//! let mut archive = ComponentArchive::new("62.0");
//! archive.add(&site)?;
//! assert_eq!(
//!     archive.paths().collect::<Vec<_>>(),
//!     ["remoteSiteSettings/Billing.remoteSite"]
//! );
//!
//! let zip: Vec<u8> = archive.to_zip()?;
//! assert!(!zip.is_empty());
//! # Ok(())
//! # }
//! ```

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{Cursor, Write};

use busbar_sf_types::common::MetadataWithContent;
use busbar_sf_types::descriptor::{Described, TypeDescriptor};
use busbar_sf_types::packaging::packages::{Package, PackageTypeMembers};
use busbar_sf_types::registry::{self, Adapter, RegisteredType};
use busbar_sf_types::traits::{MetadataType, XmlSerializable};
use zip::write::SimpleFileOptions;
use zip::{DateTime, ZipWriter};

use crate::error::{Error, ErrorKind, Result, UnsupportedReason};

/// The path of the manifest in the archive.
const MANIFEST_PATH: &str = "package.xml";

/// A deploy archive of typed metadata components: one XML file for each component and a
/// `package.xml` that lists them.
///
/// Components of several types go into one archive; [`add`](Self::add) is generic over the
/// type of each. The files are at the root of the archive, so it is deployed with the
/// `singlePackage` option, which
/// [`MetadataClient::deploy_component_archive`](crate::MetadataClient::deploy_component_archive)
/// sets.
///
/// The `Debug` output names the API version and the paths, and none of the components'
/// content.
#[derive(Clone)]
pub struct ComponentArchive {
    api_version: String,
    /// The XML of each component, by its path in the archive.
    files: BTreeMap<String, String>,
    /// The names of the components of each type of the manifest, by the type's name.
    members: BTreeMap<&'static str, BTreeSet<String>>,
}

impl ComponentArchive {
    /// Creates an archive of no components whose manifest states `api_version`, such as
    /// `62.0`.
    #[must_use]
    pub fn new(api_version: &str) -> Self {
        Self {
            api_version: api_version.to_owned(),
            files: BTreeMap::new(),
            members: BTreeMap::new(),
        }
    }

    /// Adds `component`, written as Metadata API XML, at the path the registry of metadata
    /// types gives its type.
    ///
    /// The path is the type's directory, the component's `fullName` and the type's suffix,
    /// such as `objects/Invoice__c.object`. A type that has one component of a fixed name,
    /// `CustomLabels`, takes that name: its `fullName` is absent or is that name.
    ///
    /// A type of org settings has one component too, named by its type: a `SecuritySettings`
    /// is written to `settings/Security.settings` and listed in the manifest as the member
    /// `Security` of the type `Settings`. Its `fullName` is absent or is `Security`.
    ///
    /// A second component of a type and `fullName` is found by comparing the names exactly
    /// as they are given. Two spellings that an org may take for one component, such as a name
    /// with `(` and the same name with `%28`, or two names that differ only in case, are not
    /// found: both are added, as two files and two members of the manifest.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind
    ///
    /// - [`ErrorKind::UnsupportedComponent`] when the type is not one XML file per component
    ///   or its descriptor names no type of the registry,
    /// - [`ErrorKind::MissingFullName`] when the component has no `fullName` or an empty one,
    /// - [`ErrorKind::InvalidFullName`] when the `fullName` is not usable as a file name,
    /// - [`ErrorKind::UnexpectedFullName`] when the `fullName` is not the fixed name of a type
    ///   that has one,
    /// - [`ErrorKind::DuplicateComponent`] when the archive holds a component of the same
    ///   type and exactly the same `fullName`,
    /// - [`ErrorKind::ComponentNotSerialized`] when the component does not serialize.
    ///
    /// The archive is unchanged after an error. No error holds any of the component's
    /// content, its `fullName` included.
    pub fn add<T: MetadataType>(&mut self, component: &T) -> Result<&mut Self> {
        let location = Location::of::<T>()?;
        let name = location.component_name(component)?;
        let path = format!("{}/{name}.{}", location.directory, location.suffix);
        let Entry::Vacant(file) = self.files.entry(path) else {
            return Err(Error::new(ErrorKind::DuplicateComponent {
                metadata_type: T::METADATA_TYPE_NAME,
            }));
        };
        file.insert(to_xml(component)?);
        self.members
            .entry(location.manifest_type)
            .or_default()
            .insert(name.to_owned());
        Ok(self)
    }

    /// Adds each of `components`, as [`add`](Self::add) does.
    ///
    /// # Errors
    ///
    /// Returns the error of [`add`](Self::add) for the first component that is refused. The
    /// components before it stay in the archive.
    pub fn add_all<'a, T: MetadataType>(
        &mut self,
        components: impl IntoIterator<Item = &'a T>,
    ) -> Result<&mut Self> {
        for component in components {
            self.add(component)?;
        }
        Ok(self)
    }

    /// Returns the API version the manifest states.
    #[must_use]
    pub fn api_version(&self) -> &str {
        &self.api_version
    }

    /// Returns the number of components in the archive.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Returns whether the archive holds no component.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Returns the paths of the components' files, sorted, without `package.xml`.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Returns the manifest of the archive: the members of each type, both sorted by name, and
    /// the API version.
    #[must_use]
    pub fn package(&self) -> Package {
        let types = self
            .members
            .iter()
            .map(|(name, members)| PackageTypeMembers {
                members: members.iter().cloned().collect(),
                name: (*name).to_owned(),
            })
            .collect();
        Package {
            types,
            version: self.api_version.clone(),
            ..Package::default()
        }
    }

    /// Writes the archive as a zip file: `package.xml`, then each component's file in the
    /// order of [`paths`](Self::paths).
    ///
    /// The files are at the root of the archive, with no directory for the package around
    /// them, so the bytes are deployed with the `singlePackage` option true; an org finds no
    /// `package.xml` in them otherwise.
    /// [`MetadataClient::deploy_component_archive`](crate::MetadataClient::deploy_component_archive)
    /// sets the option, and a caller that sends the bytes with
    /// [`MetadataClient::deploy`](crate::MetadataClient::deploy) sets it
    /// itself.
    ///
    /// The same components and API version give the same bytes.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind [`ErrorKind::NoComponents`] when the archive is empty,
    /// [`ErrorKind::ComponentNotSerialized`] when the manifest does not serialize, and
    /// [`ErrorKind::Io`] when the zip file is not written.
    pub fn to_zip(&self) -> Result<Vec<u8>> {
        if self.is_empty() {
            return Err(Error::new(ErrorKind::NoComponents));
        }
        let manifest = to_xml(&self.package())?;
        let files = self
            .files
            .iter()
            .map(|(path, xml)| (path.as_str(), xml.as_str()));
        // A fixed modification time, so the bytes do not depend on when they are written.
        let options = SimpleFileOptions::default().last_modified_time(DateTime::DEFAULT);
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, xml) in std::iter::once((MANIFEST_PATH, manifest.as_str())).chain(files) {
            zip.start_file(path, options).map_err(zip_error)?;
            zip.write_all(xml.as_bytes())?;
        }
        Ok(zip.finish().map_err(zip_error)?.into_inner())
    }
}

impl fmt::Debug for ComponentArchive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentArchive")
            .field("api_version", &self.api_version)
            .field("paths", &self.files.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Where the registry puts the file of a component of one metadata type.
#[derive(Debug)]
struct Location {
    /// The name of the registry type, under which the manifest lists the component.
    manifest_type: &'static str,
    directory: &'static str,
    suffix: &'static str,
    /// The name every component of the type has, for a type whose file is not named by the
    /// component's `fullName`.
    fixed_name: Option<&'static str>,
}

impl Location {
    /// Returns the location of the components of `T`, or an
    /// [`ErrorKind::UnsupportedComponent`] with the reason `T` is not one XML file per
    /// component.
    fn of<T: MetadataType>() -> Result<Self> {
        Self::of_type(T::DESCRIPTOR).map_err(|reason| {
            Error::new(ErrorKind::UnsupportedComponent {
                metadata_type: T::METADATA_TYPE_NAME,
                reason,
            })
        })
    }

    /// Returns the location of the components of the type described by `descriptor`: the one
    /// its registry type gives, with the one component name of a type of org settings.
    fn of_type(descriptor: &TypeDescriptor) -> std::result::Result<Self, UnsupportedReason> {
        let entry = registry::type_of(descriptor).ok_or(UnsupportedReason::Unregistered)?;
        // The registry gives some types with content, such as `UserAuthCertificate`, no
        // adapter that says so; the type's base does.
        if descriptor.extends(MetadataWithContent::DESCRIPTOR) {
            return Err(UnsupportedReason::ContentFile);
        }
        let location = Self::of_entry(entry)?;
        Ok(match descriptor.settings_member() {
            Some(member) => Self {
                fixed_name: Some(member),
                ..location
            },
            None => location,
        })
    }

    /// Returns the location the registry entry `entry` gives the components of its type.
    ///
    /// [`Adapter::Decomposed`] splits a component in the source format only: in the Metadata
    /// API format a custom object is one file, as a type of [`Adapter::Default`] is.
    fn of_entry(entry: &'static RegisteredType) -> std::result::Result<Self, UnsupportedReason> {
        if let Some(parent) = registry::parent_of(entry) {
            return Err(UnsupportedReason::Child {
                parent: parent.name(),
            });
        }
        let suffix = match entry.adapter() {
            Adapter::Default | Adapter::Decomposed => entry.suffix(),
            Adapter::MatchingContentFile
            | Adapter::MixedContent
            | Adapter::Bundle
            | Adapter::DigitalExperience
            | Adapter::UiBundles => return Err(UnsupportedReason::ContentFile),
            _ => return Err(UnsupportedReason::OtherFileLayout),
        };
        if entry.folder_content_type().is_some() {
            return Err(UnsupportedReason::Folder);
        }
        if entry.folder_type().is_some() {
            return Err(UnsupportedReason::InSubdirectory);
        }
        let suffix = suffix.ok_or(UnsupportedReason::OtherFileLayout)?;
        Ok(Self {
            manifest_type: entry.name(),
            directory: entry.directory_name(),
            suffix,
            fixed_name: entry.ignore_parsed_full_name().then_some(entry.name()),
        })
    }

    /// Returns the name of `component` in its file's path and in the manifest.
    ///
    /// A component of a type with a fixed name has that name, and its `fullName` is absent or
    /// states it.
    fn component_name<'a, T: MetadataType>(&self, component: &'a T) -> Result<&'a str> {
        let metadata_type = T::METADATA_TYPE_NAME;
        match (self.fixed_name, component.api_name()) {
            (Some(fixed), None) => Ok(fixed),
            (Some(fixed), Some(name)) if name == fixed => Ok(fixed),
            (Some(expected), Some(_)) => Err(Error::new(ErrorKind::UnexpectedFullName {
                metadata_type,
                expected,
            })),
            (None, None | Some("")) => {
                Err(Error::new(ErrorKind::MissingFullName { metadata_type }))
            }
            (None, Some(name)) if is_file_name(name) => Ok(name),
            (None, Some(_)) => Err(Error::new(ErrorKind::InvalidFullName { metadata_type })),
        }
    }
}

/// Whether `name` is one path segment that names a file.
fn is_file_name(name: &str) -> bool {
    !matches!(name, "." | "..")
        && !name.contains(|c: char| matches!(c, '/' | '\\') || c.is_control())
}

/// Writes `component` as Metadata API XML.
///
/// The writer's error is dropped, because its sources can quote the component.
fn to_xml<T: MetadataType>(component: &T) -> Result<String> {
    component.to_metadata_xml().map_err(|_| {
        Error::new(ErrorKind::ComponentNotSerialized {
            metadata_type: T::METADATA_TYPE_NAME,
        })
    })
}

fn zip_error(error: zip::result::ZipError) -> Error {
    Error::with_source(ErrorKind::Io(error.to_string()), error)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use busbar_sf_types::descriptor::{catalog, TypeKind};
    use busbar_sf_types::metadata::apex::{ApexClass, StaticResource};
    use busbar_sf_types::metadata::custommetadata::{CustomLabel, CustomLabels, CustomPageWebLink};
    use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    use busbar_sf_types::metadata::layouts::Layout;
    use busbar_sf_types::metadata::objects::{CustomField, CustomObject};
    use busbar_sf_types::metadata::reports::{Report, ReportFolder};
    use busbar_sf_types::metadata::useraccess::UserAuthCertificate;
    use busbar_sf_types::settings::org_settings::{
        LeadConvertSettings, PathAssistantSettings, SecuritySettings,
    };
    use serde::{Deserialize, Serialize};
    use zip::ZipArchive;

    use super::*;

    const API_VERSION: &str = "62.0";

    /// A text that an XML writer must escape.
    const NEEDS_ESCAPING: &str = "a < b && c > \"d\" 'e'";

    fn labels() -> CustomLabels {
        CustomLabels {
            full_name: None,
            labels: vec![CustomLabel {
                full_name: Some("Greeting".to_string()),
                language: "en_US".to_string(),
                protected: true,
                short_description: "Greeting".to_string(),
                value: NEEDS_ESCAPING.to_string(),
                ..CustomLabel::default()
            }],
        }
    }

    fn site(name: &str) -> RemoteSiteSetting {
        RemoteSiteSetting {
            full_name: Some(name.to_string()),
            description: Some(NEEDS_ESCAPING.to_string()),
            is_active: true,
            url: "https://example.com/?a=1&b=2".to_string(),
            ..RemoteSiteSetting::default()
        }
    }

    fn object() -> CustomObject {
        CustomObject {
            full_name: Some("Invoice__c".to_string()),
            label: Some("Invoice <draft> & final".to_string()),
            plural_label: Some("Invoices".to_string()),
            ..CustomObject::default()
        }
    }

    /// The archive of [`labels`], two [`site`]s and [`object`].
    fn archive() -> ComponentArchive {
        let mut archive = ComponentArchive::new(API_VERSION);
        archive
            .add(&labels())
            .unwrap()
            .add_all(&[site("Zeta"), site("Alpha")])
            .unwrap()
            .add(&object())
            .unwrap();
        archive
    }

    /// The names of the files of `zip`, in the order they were written.
    fn file_names(zip: &[u8]) -> Vec<String> {
        let archive = ZipArchive::new(Cursor::new(zip)).unwrap();
        (0..archive.len())
            .map(|index| archive.name_for_index(index).unwrap().unwrap().into_owned())
            .collect()
    }

    /// The text of the file at `path` of `zip`.
    fn file_text(zip: &[u8], path: &str) -> String {
        let mut archive = ZipArchive::new(Cursor::new(zip)).unwrap();
        let mut text = String::new();
        archive
            .by_name(path)
            .unwrap_or_else(|error| panic!("{path} is in the archive: {error}"))
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    /// The path the registry gives a component of the type named `metadata_type`.
    fn registry_path(metadata_type: &str, name: &str) -> String {
        let entry = registry::type_named(metadata_type).unwrap();
        format!(
            "{}/{name}.{}",
            entry.directory_name(),
            entry.suffix().unwrap()
        )
    }

    fn refusal<T: MetadataType>(component: &T) -> ErrorKind {
        let mut archive = ComponentArchive::new(API_VERSION);
        let kind = archive.add(component).unwrap_err().kind;
        assert!(archive.is_empty(), "a refused component is not added");
        kind
    }

    fn unsupported<T: MetadataType>(component: &T) -> UnsupportedReason {
        match refusal(component) {
            ErrorKind::UnsupportedComponent {
                metadata_type,
                reason,
            } => {
                assert_eq!(metadata_type, T::METADATA_TYPE_NAME);
                reason
            }
            other => panic!("expected an unsupported component, got {other:?}"),
        }
    }

    #[test]
    fn each_file_reads_back_as_the_component_it_was_written_from() {
        let zip = archive().to_zip().unwrap();

        let read = CustomLabels::from_metadata_xml(&file_text(&zip, "labels/CustomLabels.labels"));
        assert_eq!(read.unwrap(), labels());
        for name in ["Alpha", "Zeta"] {
            let path = format!("remoteSiteSettings/{name}.remoteSite");
            let read = RemoteSiteSetting::from_metadata_xml(&file_text(&zip, &path));
            assert_eq!(read.unwrap(), site(name), "{path}");
        }
        let read = CustomObject::from_metadata_xml(&file_text(&zip, "objects/Invoice__c.object"));
        assert_eq!(read.unwrap(), object());
    }

    #[test]
    fn the_paths_are_the_registrys_directory_and_suffix() {
        let archive = archive();
        let expected = [
            registry_path("CustomLabels", "CustomLabels"),
            registry_path("CustomObject", "Invoice__c"),
            registry_path("RemoteSiteSetting", "Alpha"),
            registry_path("RemoteSiteSetting", "Zeta"),
        ];
        assert_eq!(archive.paths().collect::<Vec<_>>(), expected);
        assert_eq!(archive.len(), 4);

        let mut written = vec![MANIFEST_PATH.to_string()];
        written.extend(expected);
        assert_eq!(file_names(&archive.to_zip().unwrap()), written);
    }

    #[test]
    fn the_manifest_reads_back_as_a_package_of_the_members_and_the_version() {
        let zip = archive().to_zip().unwrap();

        let package = Package::from_metadata_xml(&file_text(&zip, MANIFEST_PATH)).unwrap();

        assert_eq!(package, archive().package());
        assert_eq!(package.version, API_VERSION);
        assert_eq!(
            manifest_types(&package),
            [
                ("CustomLabels", vec!["CustomLabels"]),
                ("CustomObject", vec!["Invoice__c"]),
                ("RemoteSiteSetting", vec!["Alpha", "Zeta"]),
            ]
        );
    }

    #[test]
    fn a_text_that_needs_escaping_is_escaped_in_the_file_and_survives() {
        let zip = archive().to_zip().unwrap();

        let xml = file_text(&zip, "labels/CustomLabels.labels");
        assert!(xml.contains("a &lt; b &amp;&amp; c"), "{xml}");
        assert!(!xml.contains(NEEDS_ESCAPING), "{xml}");
        let read = CustomLabels::from_metadata_xml(&xml).unwrap();
        assert_eq!(read.labels[0].value, NEEDS_ESCAPING);

        let xml = file_text(&zip, "remoteSiteSettings/Alpha.remoteSite");
        let read = RemoteSiteSetting::from_metadata_xml(&xml).unwrap();
        assert_eq!(read.description.as_deref(), Some(NEEDS_ESCAPING));
        assert_eq!(read.url, "https://example.com/?a=1&b=2");
    }

    #[test]
    fn a_file_is_a_metadata_api_document_of_its_type() {
        let zip = archive().to_zip().unwrap();
        let xml = file_text(&zip, "remoteSiteSettings/Alpha.remoteSite");
        assert!(
            xml.starts_with(concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<RemoteSiteSetting xmlns=\"http://soap.sforce.com/2006/04/metadata\">"
            )),
            "{xml}"
        );
        let manifest = file_text(&zip, MANIFEST_PATH);
        assert!(
            manifest.contains("<Package xmlns=\"http://soap.sforce.com/2006/04/metadata\">"),
            "{manifest}"
        );
        assert!(manifest.contains("<version>62.0</version>"), "{manifest}");
    }

    #[test]
    fn the_same_components_give_the_same_bytes_whatever_order_they_are_added_in() {
        let mut reversed = ComponentArchive::new(API_VERSION);
        reversed
            .add(&object())
            .unwrap()
            .add_all(&[site("Alpha"), site("Zeta")])
            .unwrap()
            .add(&labels())
            .unwrap();
        assert_eq!(reversed.to_zip().unwrap(), archive().to_zip().unwrap());
    }

    #[test]
    fn a_type_of_one_fixed_name_takes_it_without_a_full_name_or_with_that_one() {
        for full_name in [None, Some("CustomLabels".to_string())] {
            let named = CustomLabels {
                full_name,
                ..labels()
            };
            let mut archive = ComponentArchive::new(API_VERSION);
            archive.add(&named).unwrap();
            assert_eq!(
                archive.paths().collect::<Vec<_>>(),
                ["labels/CustomLabels.labels"]
            );
            assert_eq!(archive.package().types[0].members, ["CustomLabels"]);
        }
    }

    #[test]
    fn a_type_of_one_fixed_name_is_refused_with_another_full_name() {
        let named = CustomLabels {
            full_name: Some("Other".to_string()),
            ..labels()
        };
        let kind = refusal(&named);
        assert!(
            matches!(
                kind,
                ErrorKind::UnexpectedFullName {
                    metadata_type: "CustomLabels",
                    expected: "CustomLabels"
                }
            ),
            "{kind:?}"
        );
        assert_eq!(
            kind.to_string(),
            "a CustomLabels component is named CustomLabels"
        );
    }

    #[test]
    fn the_debug_output_holds_no_component_content() {
        let debug = format!("{:?}", archive());
        assert!(debug.contains("objects/Invoice__c.object"), "{debug}");
        assert!(!debug.contains("example.com"), "{debug}");
        assert!(!debug.contains("draft"), "{debug}");
    }

    #[test]
    fn an_archive_of_no_components_is_refused() {
        let archive = ComponentArchive::new(API_VERSION);
        let error = archive.to_zip().unwrap_err();
        assert!(matches!(error.kind, ErrorKind::NoComponents), "{error:?}");
    }

    #[test]
    fn a_component_without_a_full_name_is_refused() {
        for full_name in [None, Some(String::new())] {
            let unnamed = RemoteSiteSetting {
                full_name,
                ..site("Unused")
            };
            let kind = refusal(&unnamed);
            assert!(
                matches!(
                    kind,
                    ErrorKind::MissingFullName {
                        metadata_type: "RemoteSiteSetting"
                    }
                ),
                "{kind:?}"
            );
            assert_eq!(
                kind.to_string(),
                "a RemoteSiteSetting component has no full name"
            );
        }
    }

    #[test]
    fn a_full_name_that_is_not_a_file_name_is_refused_and_not_quoted() {
        for name in ["../Escape", "a/b", "a\\b", "..", ".", "line\nbreak"] {
            let kind = refusal(&site(name));
            assert!(
                matches!(
                    kind,
                    ErrorKind::InvalidFullName {
                        metadata_type: "RemoteSiteSetting"
                    }
                ),
                "{name:?}: {kind:?}"
            );
            assert_eq!(
                kind.to_string(),
                "the full name of a RemoteSiteSetting component is not a file name"
            );
        }
    }

    #[test]
    fn a_second_component_of_the_same_type_and_name_is_refused() {
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&site("Alpha")).unwrap();
        let other = RemoteSiteSetting {
            url: "https://other.example.com".to_string(),
            ..site("Alpha")
        };

        let error = archive.add(&other).unwrap_err();

        assert!(
            matches!(
                error.kind,
                ErrorKind::DuplicateComponent {
                    metadata_type: "RemoteSiteSetting"
                }
            ),
            "{error:?}"
        );
        let zip = archive.to_zip().unwrap();
        let kept = file_text(&zip, "remoteSiteSettings/Alpha.remoteSite");
        assert_eq!(
            RemoteSiteSetting::from_metadata_xml(&kept).unwrap(),
            site("Alpha"),
            "the first component stays"
        );
    }

    #[test]
    fn two_spellings_of_a_name_are_two_components() {
        let layout = |name: &str| Layout {
            full_name: Some(name.to_string()),
            ..Layout::default()
        };
        let mut archive = ComponentArchive::new(API_VERSION);
        archive
            .add(&layout("Account-Sales (Marketing) Layout"))
            .unwrap()
            .add(&layout("Account-Sales %28Marketing%29 Layout"))
            .unwrap()
            .add(&layout("account-sales (marketing) layout"))
            .unwrap();
        assert_eq!(archive.len(), 3);
        assert_eq!(archive.package().types[0].members.len(), 3);
    }

    #[test]
    fn a_type_with_a_content_file_is_refused() {
        let class = ApexClass {
            full_name: Some("Billing".to_string()),
            ..ApexClass::default()
        };
        assert_eq!(unsupported(&class), UnsupportedReason::ContentFile);

        let resource = StaticResource {
            full_name: Some("Logo".to_string()),
            ..StaticResource::default()
        };
        assert_eq!(unsupported(&resource), UnsupportedReason::ContentFile);
        assert_eq!(
            refusal(&resource).to_string(),
            "StaticResource components are not deployed from typed values: \
             the type needs content files beside its metadata file"
        );
    }

    #[test]
    fn a_child_type_is_refused_and_names_its_parent() {
        let field = CustomField {
            full_name: Some("Invoice__c.Amount__c".to_string()),
            ..CustomField::default()
        };
        assert_eq!(
            unsupported(&field),
            UnsupportedReason::Child {
                parent: "CustomObject"
            }
        );

        let label = CustomLabel {
            full_name: Some("Greeting".to_string()),
            ..CustomLabel::default()
        };
        assert_eq!(
            unsupported(&label),
            UnsupportedReason::Child {
                parent: "CustomLabels"
            }
        );
    }

    #[test]
    fn a_type_stored_in_subdirectories_and_a_folder_type_are_refused() {
        let report = Report {
            full_name: Some("Sales/Pipeline".to_string()),
            ..Report::default()
        };
        assert_eq!(unsupported(&report), UnsupportedReason::InSubdirectory);
        assert_eq!(
            refusal(&report).to_string(),
            "Report components are not deployed from typed values: \
             the type's files are in subdirectories of its directory"
        );

        let folder = ReportFolder {
            full_name: Some("Sales".to_string()),
            ..ReportFolder::default()
        };
        assert_eq!(unsupported(&folder), UnsupportedReason::Folder);
    }

    #[test]
    fn a_type_whose_base_holds_content_is_refused_whatever_its_adapter() {
        let entry = registry::type_named("UserAuthCertificate").unwrap();
        assert_eq!(entry.adapter(), Adapter::Default);
        let certificate = UserAuthCertificate {
            full_name: Some("Signing".to_string()),
            ..UserAuthCertificate::default()
        };
        assert_eq!(unsupported(&certificate), UnsupportedReason::ContentFile);
    }

    #[test]
    fn a_type_with_a_legacy_suffix_is_placed_by_its_suffix() {
        let link = CustomPageWebLink {
            full_name: Some("Help".to_string()),
            ..CustomPageWebLink::default()
        };
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&link).unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            ["weblinks/Help.weblink"]
        );
    }

    #[test]
    fn a_full_name_with_spaces_and_parentheses_is_written_as_it_is() {
        let layout = Layout {
            full_name: Some("Account-Sales (Marketing) Layout".to_string()),
            ..Layout::default()
        };
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&layout).unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            ["layouts/Account-Sales (Marketing) Layout.layout"]
        );
        assert_eq!(
            archive.package().types[0].members,
            ["Account-Sales (Marketing) Layout"]
        );
        let zip = archive.to_zip().unwrap();
        let xml = file_text(&zip, "layouts/Account-Sales (Marketing) Layout.layout");
        assert_eq!(Layout::from_metadata_xml(&xml).unwrap(), layout);
    }

    /// Declares a metadata type that is not one of the types crate's, named `$name` in the
    /// Metadata API and of the kind `$kind`, whose descriptor is the one of those facts changed
    /// by the `with_` calls `$stated`.
    macro_rules! mock_type {
        ($type:ident, $name:literal, $kind:expr $(, $stated:ident($value:literal))*) => {
            impl Described for $type {
                const DESCRIPTOR: &'static TypeDescriptor =
                    &TypeDescriptor::new(stringify!($type), Some($name), $kind, "tests", "typed")
                        $(.$stated($value))*;
            }

            impl MetadataType for $type {
                const METADATA_TYPE_NAME: &'static str = $name;

                fn api_name(&self) -> Option<&str> {
                    self.full_name.as_deref()
                }
            }
        };
    }

    /// A metadata type whose descriptor names no registry type.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Unlisted {
        full_name: Option<String>,
    }
    mock_type!(Unlisted, "Unlisted", TypeKind::MetadataComponent);

    /// A type that has the name of a registry type and whose descriptor names none.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct UnstatedSite {
        full_name: Option<String>,
    }
    mock_type!(
        UnstatedSite,
        "RemoteSiteSetting",
        TypeKind::MetadataComponent
    );

    /// A type of the settings kind whose descriptor names no registry type and no member.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct UnstatedSettings {
        full_name: Option<String>,
    }
    mock_type!(UnstatedSettings, "UnstatedSettings", TypeKind::Settings);

    /// A type of org settings whose descriptor states the registry type and the member.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct MockSettings {
        full_name: Option<String>,
    }
    mock_type!(
        MockSettings,
        "MockSettings",
        TypeKind::Settings,
        with_registry_type_name("Settings"),
        with_settings_member("Mock")
    );

    /// A type the registry places whose value does not serialize.
    #[derive(Debug, Clone, Deserialize)]
    struct Unwritable {
        full_name: Option<String>,
    }
    mock_type!(
        Unwritable,
        "RemoteSiteSetting",
        TypeKind::MetadataComponent,
        with_registry_type_name("RemoteSiteSetting")
    );

    /// The text of the error [`Unwritable`] fails to serialize with.
    const UNWRITABLE_SECRET: &str = "the content of the component";

    impl Serialize for Unwritable {
        fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom(UNWRITABLE_SECRET))
        }
    }

    #[test]
    fn a_type_the_registry_does_not_list_is_refused() {
        let unlisted = Unlisted {
            full_name: Some("Anything".to_string()),
        };
        assert_eq!(unsupported(&unlisted), UnsupportedReason::Unregistered);
    }

    #[test]
    fn a_type_is_placed_by_what_its_descriptor_states_and_not_by_its_name() {
        let site = UnstatedSite {
            full_name: Some("Alpha".to_string()),
        };
        assert_eq!(unsupported(&site), UnsupportedReason::Unregistered);
        assert_eq!(
            refusal(&site).to_string(),
            "RemoteSiteSetting components are not deployed from typed values: \
             the type's descriptor names no type of the registry of metadata types"
        );

        let settings = UnstatedSettings {
            full_name: Some("Unstated".to_string()),
        };
        assert_eq!(unsupported(&settings), UnsupportedReason::Unregistered);
    }

    #[test]
    fn a_settings_type_outside_the_types_crate_is_placed_by_its_stated_member() {
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&MockSettings { full_name: None }).unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            ["settings/Mock.settings"]
        );
        assert_eq!(
            manifest_types(&archive.package()),
            [("Settings", vec!["Mock"])]
        );
    }

    fn security() -> SecuritySettings {
        SecuritySettings {
            enable_admin_login_as_any_user: Some(true),
            ..SecuritySettings::default()
        }
    }

    fn path_assistant() -> PathAssistantSettings {
        PathAssistantSettings {
            path_assistant_enabled: Some(true),
            ..PathAssistantSettings::default()
        }
    }

    /// The types of the manifest `package` with the members of each.
    fn manifest_types(package: &Package) -> Vec<(&str, Vec<&str>)> {
        package
            .types
            .iter()
            .map(|members| {
                let names = members.members.iter().map(String::as_str).collect();
                (members.name.as_str(), names)
            })
            .collect()
    }

    #[test]
    fn a_settings_type_is_one_file_of_the_settings_directory_named_by_its_member() {
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&security()).unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            ["settings/Security.settings"]
        );
        assert_eq!(
            manifest_types(&archive.package()),
            [("Settings", vec!["Security"])]
        );

        let zip = archive.to_zip().unwrap();
        let xml = file_text(&zip, "settings/Security.settings");
        assert!(
            xml.starts_with(concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<SecuritySettings xmlns=\"http://soap.sforce.com/2006/04/metadata\">"
            )),
            "{xml}"
        );
        assert_eq!(
            SecuritySettings::from_metadata_xml(&xml).unwrap(),
            security()
        );
        let package = Package::from_metadata_xml(&file_text(&zip, MANIFEST_PATH)).unwrap();
        assert_eq!(package, archive.package());
    }

    #[test]
    fn settings_types_are_members_of_the_one_manifest_type_settings() {
        let mut archive = ComponentArchive::new(API_VERSION);
        archive
            .add(&security())
            .unwrap()
            .add(&path_assistant())
            .unwrap()
            .add(&site("Alpha"))
            .unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            [
                "remoteSiteSettings/Alpha.remoteSite",
                "settings/PathAssistant.settings",
                "settings/Security.settings",
            ]
        );
        assert_eq!(
            manifest_types(&archive.package()),
            [
                ("RemoteSiteSetting", vec!["Alpha"]),
                ("Settings", vec!["PathAssistant", "Security"]),
            ]
        );
        let zip = archive.to_zip().unwrap();
        let xml = file_text(&zip, "settings/PathAssistant.settings");
        assert_eq!(
            PathAssistantSettings::from_metadata_xml(&xml).unwrap(),
            path_assistant()
        );
    }

    #[test]
    fn a_settings_type_takes_its_member_as_full_name_and_refuses_another() {
        let named = SecuritySettings {
            full_name: Some("Security".to_string()),
            ..security()
        };
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&named).unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            ["settings/Security.settings"]
        );

        for other in ["SecuritySettings", "Other", ""] {
            let named = SecuritySettings {
                full_name: Some(other.to_string()),
                ..security()
            };
            let kind = refusal(&named);
            assert!(
                matches!(
                    kind,
                    ErrorKind::UnexpectedFullName {
                        metadata_type: "SecuritySettings",
                        expected: "Security"
                    }
                ),
                "{other:?}: {kind:?}"
            );
            assert_eq!(
                kind.to_string(),
                "a SecuritySettings component is named Security"
            );
        }
    }

    #[test]
    fn a_second_component_of_one_settings_type_is_refused() {
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&security()).unwrap();
        let error = archive.add(&SecuritySettings::default()).unwrap_err();
        assert!(
            matches!(
                error.kind,
                ErrorKind::DuplicateComponent {
                    metadata_type: "SecuritySettings"
                }
            ),
            "{error:?}"
        );
        assert_eq!(archive.len(), 1);
    }

    #[test]
    fn a_type_named_settings_with_a_registry_type_of_its_own_is_placed_by_that_type() {
        let lead_convert = LeadConvertSettings {
            full_name: Some("LeadConvertSettings".to_string()),
            allow_owner_change: Some(true),
            ..LeadConvertSettings::default()
        };
        let mut archive = ComponentArchive::new(API_VERSION);
        archive.add(&lead_convert).unwrap();
        assert_eq!(
            archive.paths().collect::<Vec<_>>(),
            ["LeadConvertSettings/LeadConvertSettings.LeadConvertSetting"]
        );
        assert_eq!(
            manifest_types(&archive.package()),
            [("LeadConvertSettings", vec!["LeadConvertSettings"])]
        );
        let unnamed = LeadConvertSettings::default();
        assert!(
            matches!(
                refusal(&unnamed),
                ErrorKind::MissingFullName {
                    metadata_type: "LeadConvertSettings"
                }
            ),
            "a component of a registry type of its own is named by its full name"
        );
    }

    /// Every settings type of the types crate that this build compiles in.
    #[test]
    fn every_settings_type_is_placed_in_the_settings_directory_by_its_member() {
        let mut members = BTreeSet::new();
        for descriptor in catalog().types() {
            if descriptor.kind() != TypeKind::Settings {
                continue;
            }
            let name = descriptor.rust_name();
            let location = Location::of_type(descriptor)
                .unwrap_or_else(|reason| panic!("{name} is placed: {reason}"));
            assert_eq!(
                (location.manifest_type, location.directory, location.suffix),
                ("Settings", "settings", "settings"),
                "{name}"
            );
            let member = location
                .fixed_name
                .unwrap_or_else(|| panic!("{name} has one component name"));
            assert!(is_file_name(member), "{name}");
            assert_eq!(
                descriptor.salesforce_name(),
                Some(&*format!("{member}Settings"))
            );
            assert!(members.insert(member), "{member} names two types");
        }
        assert!(members.contains("Security"));
        assert!(members.len() > 100, "{} settings types", members.len());
    }

    /// Every metadata component type of the types crate that this build compiles in, the
    /// settings types apart.
    #[test]
    fn every_placed_component_type_is_listed_under_its_name_and_holds_no_content() {
        let mut placed_types = 0;
        let mut refused_for_the_base_alone = Vec::new();
        for descriptor in catalog().types() {
            if descriptor.kind() != TypeKind::MetadataComponent {
                continue;
            }
            let name = descriptor.rust_name();
            match Location::of_type(descriptor) {
                Ok(location) => {
                    assert_eq!(
                        Some(location.manifest_type),
                        descriptor.salesforce_name(),
                        "{name}"
                    );
                    assert!(
                        !descriptor.extends(MetadataWithContent::DESCRIPTOR),
                        "{name}"
                    );
                    placed_types += 1;
                }
                Err(UnsupportedReason::ContentFile) => {
                    let entry = registry::type_of(descriptor)
                        .unwrap_or_else(|| panic!("{name} names a registry type"));
                    if Location::of_entry(entry).is_ok() {
                        refused_for_the_base_alone.push(name);
                    }
                }
                Err(_) => {}
            }
        }
        // The types the registry entry alone would place, refused because their base holds
        // content.
        assert_eq!(refused_for_the_base_alone, ["UserAuthCertificate"]);
        assert!(placed_types > 50, "{placed_types} placed types");
    }

    #[test]
    fn a_component_that_does_not_serialize_is_refused_without_the_writers_error() {
        let unwritable = Unwritable {
            full_name: Some("Alpha".to_string()),
        };
        let mut archive = ComponentArchive::new(API_VERSION);

        let error = archive.add(&unwritable).unwrap_err();

        assert!(
            matches!(
                error.kind,
                ErrorKind::ComponentNotSerialized {
                    metadata_type: "RemoteSiteSetting"
                }
            ),
            "{error:?}"
        );
        assert!(error.source.is_none(), "{error:?}");
        assert!(!format!("{error:?} {error}").contains(UNWRITABLE_SECRET));
        assert!(archive.is_empty());
        assert_eq!(archive.package().types, []);
    }

    /// The names of the top-level registry types `of_entry` answers with `reason`, sorted.
    fn refused_for(reason: UnsupportedReason) -> Vec<&'static str> {
        registry::types()
            .iter()
            .filter(|entry| Location::of_entry(entry).err() == Some(reason))
            .map(RegisteredType::name)
            .collect()
    }

    /// The top-level registry types `of_entry` places.
    fn placed() -> impl Iterator<Item = (&'static RegisteredType, Location)> {
        registry::types()
            .iter()
            .filter_map(|entry| Some((entry, Location::of_entry(entry).ok()?)))
    }

    #[test]
    fn every_registry_type_is_placed_or_refused_for_a_pinned_reason() {
        let content_file = refused_for(UnsupportedReason::ContentFile);
        for name in &content_file {
            let entry = registry::type_named(name).unwrap();
            assert!(
                !matches!(entry.adapter(), Adapter::Default | Adapter::Decomposed),
                "{name} has an adapter of one file per component"
            );
            // The generated type of the entry, where this build compiles it in, holds content.
            if let Some(descriptor) = entry.descriptor() {
                assert!(
                    descriptor.extends(MetadataWithContent::DESCRIPTOR),
                    "{name}"
                );
            }
        }
        for name in ["ApexClass", "StaticResource", "LightningComponentBundle"] {
            assert!(content_file.contains(&name), "{name}");
        }
        assert_eq!(
            refused_for(UnsupportedReason::InSubdirectory),
            IN_SUBDIRECTORY
        );
        assert_eq!(refused_for(UnsupportedReason::Folder), FOLDER);
        assert_eq!(
            refused_for(UnsupportedReason::OtherFileLayout),
            OTHER_FILE_LAYOUT
        );
        // Each is refused for its adapter, and none for a missing suffix.
        for name in OTHER_FILE_LAYOUT {
            let entry = registry::type_named(name).unwrap();
            assert!(
                matches!(
                    entry.adapter(),
                    Adapter::ComputeApp | Adapter::D360 | Adapter::Enrichment
                ),
                "{name} has the adapter {:?}",
                entry.adapter()
            );
        }
        let refused =
            content_file.len() + IN_SUBDIRECTORY.len() + FOLDER.len() + OTHER_FILE_LAYOUT.len();
        assert_eq!(placed().count() + refused, registry::types().len());

        for parent in registry::types() {
            for child in parent.children() {
                assert_eq!(
                    Location::of_entry(child).err(),
                    Some(UnsupportedReason::Child {
                        parent: parent.name()
                    }),
                    "{}",
                    child.name()
                );
            }
        }
    }

    /// What the registry states of the placed types besides directory and suffix. A regenerated
    /// registry that states more of one fails here, before a component is written to a path
    /// that statement changes.
    #[test]
    fn a_placed_type_has_nothing_that_changes_its_one_file() {
        let mut fixed_names = Vec::new();
        let mut legacy_suffixes = Vec::new();
        // `add` finds a second component of a type and name by its path, so no two placed
        // types have one directory and suffix.
        let mut directories_and_suffixes = BTreeSet::new();
        for (entry, location) in placed() {
            let name = entry.name();
            assert!(
                directories_and_suffixes.insert((location.directory, location.suffix)),
                "{name} has the directory and the suffix of another placed type"
            );
            assert_eq!(location.manifest_type, name);
            assert!(is_file_name(location.directory), "{name}");
            assert!(is_file_name(location.suffix), "{name}");
            // A legacy suffix only recognises existing source files of the type and is never
            // written: an org validates `weblinks/<name>.weblink`.
            if let Some(legacy_suffix) = entry.legacy_suffix() {
                assert_ne!(location.suffix, legacy_suffix, "{name}");
                legacy_suffixes.push(name);
            }
            assert!(!entry.in_folder(), "{name}");
            assert_eq!(entry.meta_file_suffix(), None, "{name}");
            assert_eq!(entry.version_separator(), None, "{name}");
            assert_eq!(entry.alias_for(), None, "{name}");
            assert!(entry.is_addressable(), "{name}");
            assert!(!entry.unaddressable_without_parent(), "{name}");
            fixed_names.extend(location.fixed_name);
        }
        assert_eq!(fixed_names, ["CustomLabels"]);
        assert_eq!(legacy_suffixes, ["CustomPageWebLink"]);
    }

    const IN_SUBDIRECTORY: &[&str] = &[
        "Dashboard",
        "Report",
        "Territory2",
        "Territory2Model",
        "Territory2Rule",
    ];
    const FOLDER: &[&str] = &[
        "DashboardFolder",
        "DocumentFolder",
        "EmailFolder",
        "EmailTemplateFolder",
        "ReportFolder",
    ];
    /// The types of the adapters `computeApp`, `d360` and `enrichment`.
    const OTHER_FILE_LAYOUT: &[&str] = &[
        "ActivationTarget",
        "CalculatedInsight",
        "ComputeApp",
        "CustomObject.PilotAIGeneratedDescriptionEnrichment",
        "DataAction",
        "DataActionTarget",
        "DataConnection",
        "DataGraph",
        "DataLakeObject",
        "DataModelObject",
        "DataModelObjectMapping",
        "DataModelObjectRelationship",
        "DataStream",
        "DataTransform",
        "DataspaceMember",
        "IdentityResolution",
        "MarketSegment",
        "MarketSegmentActivation",
        "SecondaryIndex",
    ];
}
