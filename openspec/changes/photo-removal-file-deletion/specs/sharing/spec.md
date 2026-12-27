# Sharing Spec Delta — Photo Removal File Deletion

Delta for the `sharing` domain. On archive, the MODIFIED requirement replaces
the text in [`openspec/specs/sharing/spec.md`](../../../../specs/sharing/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## MODIFIED Requirements

### Requirement: Live Share Content

A share SHALL be a live view of its source folder, project, or collection (ADR-008):
photos added after share creation SHALL appear in the gallery once their web-sized
renditions have been generated, and photos removed SHALL no longer be served.
When the owner removes a photo from a collection, the Hub SHALL delete that
photo's rendition rows and stored rendition files (best-effort after commit;
failures are logged and do not restore serving). Share revocation or expiration
SHALL NOT delete rendition files — access is denied only, and the owner can
extend an expiration to restore access (ADR-011 point 2 unchanged).

#### Scenario: Photo added after sharing
- **WHEN** the owner adds a photo to the shared collection and syncs
- **THEN** the photo SHALL appear in the gallery after its rendition is generated

#### Scenario: Photo removed after sharing
- **WHEN** the owner removes a photo from the shared collection
- **THEN** the photo SHALL no longer be served through the share
- **AND** the Hub SHALL delete the photo's rendition rows and stored files

#### Scenario: Share ends
- **WHEN** a share is revoked or reaches its expiration
- **THEN** access through that share SHALL be denied
- **AND** the underlying rendition files SHALL be kept (other shares of the same
  collection and extend-to-restore are unaffected)
