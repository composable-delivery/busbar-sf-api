//! [`ComponentArchive`]: a deploy archive written from typed metadata components.
//!
//! The archive is built in memory and needs no client. Each component is a value of a type
//! `busbar-sf-types` generates, written as Metadata API XML by that crate's writer
//! ([`XmlSerializable::to_metadata_xml`]) at the path its registry of metadata types gives:
//! the type's directory, the component's `fullName` and the type's file suffix. The manifest,
//! `package.xml`, is the generated [`Package`] written by the same writer.
//!
//! Only a type whose component is one XML file is written. A type that needs more, or that the
//! registry does not list, is refused with [`ErrorKind::UnsupportedComponent`]:
//!
//! | [`UnsupportedComponent`] | Refused types | Examples |
//! |---|---|---|
//! | `Unregistered` | types the registry does not list by their Metadata API name | `SecuritySettings` |
//! | `ContentFile` | types with content files beside the metadata file | `ApexClass`, `StaticResource`, `LightningComponentBundle` |
//! | `Child` | types written inside their parent's file | `CustomField`, `CustomLabel` |
//! | `InFolder` | types stored in folders | `Report`, `Dashboard` |
//! | `Folder` | folder types | `ReportFolder` |
//! | `Layout` | types with any other file layout | `CustomPageWebLink` |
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
use busbar_sf_types::descriptor::Described;
use busbar_sf_types::packaging::packages::{Package, PackageTypeMembers};
use busbar_sf_types::registry::{self, Adapter, RegisteredType};
use busbar_sf_types::traits::{MetadataType, XmlSerializable};
use zip::write::SimpleFileOptions;
use zip::{DateTime, ZipWriter};

use crate::error::{Error, ErrorKind, Result, UnsupportedComponent};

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
    /// The full names of the components of each type, by the type's Metadata API name.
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
    /// such as `CustomLabels`, takes that name and needs no `fullName`.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind
    ///
    /// - [`ErrorKind::UnsupportedComponent`] when the type is not one XML file per component
    ///   or is not in the registry,
    /// - [`ErrorKind::MissingFullName`] when the component has no `fullName` or an empty one,
    /// - [`ErrorKind::InvalidFullName`] when the `fullName` is not usable as a file name,
    /// - [`ErrorKind::DuplicateComponent`] when the archive holds a component of the same
    ///   type and `fullName`,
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
            .entry(T::METADATA_TYPE_NAME)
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
struct Location {
    metadata_type: &'static str,
    directory: &'static str,
    suffix: &'static str,
    /// The name every component of the type has, for a type whose file is not named by the
    /// component's `fullName`.
    fixed_name: Option<&'static str>,
}

impl Location {
    /// Returns the location of the components of `T`, or the reason `T` is not one XML file
    /// per component.
    fn of<T: MetadataType>() -> Result<Self> {
        let metadata_type = T::METADATA_TYPE_NAME;
        let unsupported = |reason| {
            Error::new(ErrorKind::UnsupportedComponent {
                metadata_type,
                reason,
            })
        };
        let Some(entry) = registry::type_named(metadata_type) else {
            return Err(unsupported(UnsupportedComponent::Unregistered));
        };
        let top_level = registry::types()
            .iter()
            .any(|candidate| std::ptr::eq(candidate, entry));
        if !top_level {
            let reason =
                registry::parent_of(entry).map_or(UnsupportedComponent::Layout, |parent| {
                    UnsupportedComponent::Child {
                        parent: parent.name(),
                    }
                });
            return Err(unsupported(reason));
        }
        if has_content_files(entry) || T::DESCRIPTOR.extends(MetadataWithContent::DESCRIPTOR) {
            return Err(unsupported(UnsupportedComponent::ContentFile));
        }
        if entry.folder_content_type().is_some() {
            return Err(unsupported(UnsupportedComponent::Folder));
        }
        if entry.in_folder() || entry.folder_type().is_some() {
            return Err(unsupported(UnsupportedComponent::InFolder));
        }
        let Some(suffix) = entry.suffix().filter(|_| is_one_xml_file(entry)) else {
            return Err(unsupported(UnsupportedComponent::Layout));
        };
        Ok(Self {
            metadata_type,
            directory: entry.directory_name(),
            suffix,
            fixed_name: entry.ignore_parsed_full_name().then_some(entry.name()),
        })
    }

    /// Returns the name of `component` in its file's path and in the manifest.
    fn component_name<'a, T: MetadataType>(&self, component: &'a T) -> Result<&'a str> {
        if let Some(name) = self.fixed_name {
            return Ok(name);
        }
        let metadata_type = self.metadata_type;
        match component.api_name() {
            None | Some("") => Err(Error::new(ErrorKind::MissingFullName { metadata_type })),
            Some(name) if is_file_name(name) => Ok(name),
            Some(_) => Err(Error::new(ErrorKind::InvalidFullName { metadata_type })),
        }
    }
}

/// Whether the registry's adapter of `entry` finds content files beside the metadata file.
fn has_content_files(entry: &RegisteredType) -> bool {
    matches!(
        entry.adapter(),
        Adapter::MatchingContentFile
            | Adapter::MixedContent
            | Adapter::Bundle
            | Adapter::DigitalExperience
            | Adapter::UiBundles
    )
}

/// Whether a component of `entry` is, in the Metadata API format, one XML file named
/// `fullName.suffix`: the registry states nothing that changes the file's name or splits it.
///
/// [`Adapter::Decomposed`] splits a component in the source format only; in the Metadata API
/// format a custom object is one file.
fn is_one_xml_file(entry: &RegisteredType) -> bool {
    matches!(entry.adapter(), Adapter::Default | Adapter::Decomposed)
        && entry.meta_file_suffix().is_none()
        && entry.legacy_suffix().is_none()
        && entry.version_separator().is_none()
        && entry.alias_for().is_none()
        && entry.is_addressable()
        && !entry.unaddressable_without_parent()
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

    use busbar_sf_types::descriptor::{TypeDescriptor, TypeKind};
    use busbar_sf_types::metadata::apex::{ApexClass, StaticResource};
    use busbar_sf_types::metadata::custommetadata::{CustomLabel, CustomLabels, CustomPageWebLink};
    use busbar_sf_types::metadata::integration::RemoteSiteSetting;
    use busbar_sf_types::metadata::objects::{CustomField, CustomObject};
    use busbar_sf_types::metadata::reports::{Report, ReportFolder};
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

    fn unsupported<T: MetadataType>(component: &T) -> UnsupportedComponent {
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
        let types: Vec<(&str, Vec<&str>)> = package
            .types
            .iter()
            .map(|members| {
                let names = members.members.iter().map(String::as_str).collect();
                (members.name.as_str(), names)
            })
            .collect();
        assert_eq!(
            types,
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
    fn a_type_of_one_fixed_name_takes_it_whatever_its_full_name() {
        let named = CustomLabels {
            full_name: Some("Ignored".to_string()),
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
    fn a_type_with_a_content_file_is_refused() {
        let class = ApexClass {
            full_name: Some("Billing".to_string()),
            ..ApexClass::default()
        };
        assert_eq!(unsupported(&class), UnsupportedComponent::ContentFile);

        let resource = StaticResource {
            full_name: Some("Logo".to_string()),
            ..StaticResource::default()
        };
        assert_eq!(unsupported(&resource), UnsupportedComponent::ContentFile);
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
            UnsupportedComponent::Child {
                parent: "CustomObject"
            }
        );

        let label = CustomLabel {
            full_name: Some("Greeting".to_string()),
            ..CustomLabel::default()
        };
        assert_eq!(
            unsupported(&label),
            UnsupportedComponent::Child {
                parent: "CustomLabels"
            }
        );
    }

    #[test]
    fn a_type_stored_in_folders_and_a_folder_type_are_refused() {
        let report = Report {
            full_name: Some("Sales/Pipeline".to_string()),
            ..Report::default()
        };
        assert_eq!(unsupported(&report), UnsupportedComponent::InFolder);

        let folder = ReportFolder {
            full_name: Some("Sales".to_string()),
            ..ReportFolder::default()
        };
        assert_eq!(unsupported(&folder), UnsupportedComponent::Folder);
    }

    #[test]
    fn a_type_with_another_file_layout_is_refused() {
        let link = CustomPageWebLink {
            full_name: Some("Help".to_string()),
            ..CustomPageWebLink::default()
        };
        assert_eq!(unsupported(&link), UnsupportedComponent::Layout);
    }

    /// A metadata type the registry does not list.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Unlisted {
        #[serde(rename = "fullName")]
        full_name: Option<String>,
    }

    static UNLISTED_DESCRIPTOR: TypeDescriptor = TypeDescriptor::new(
        "Unlisted",
        Some("Unlisted"),
        TypeKind::MetadataComponent,
        "tests",
        "typed",
    );

    impl Described for Unlisted {
        const DESCRIPTOR: &'static TypeDescriptor = &UNLISTED_DESCRIPTOR;
    }

    impl MetadataType for Unlisted {
        const METADATA_TYPE_NAME: &'static str = "Unlisted";

        fn api_name(&self) -> Option<&str> {
            self.full_name.as_deref()
        }
    }

    #[test]
    fn a_type_the_registry_does_not_list_is_refused() {
        let unlisted = Unlisted {
            full_name: Some("Anything".to_string()),
        };
        assert_eq!(unsupported(&unlisted), UnsupportedComponent::Unregistered);
    }
}
