pub(crate) mod accounts;
use crate::domain::{
    contracts::{ProfileRequest, ProfileSnapshot},
    ProfileError,
};

pub(crate) fn profile_snapshot(
    profile: &ProfileSnapshot,
    request: ProfileRequest,
) -> Result<ProfileSnapshot, ProfileError> {
    if request.profile_id.as_str() != profile.profile_id {
        return Err(ProfileError::NotFound);
    }
    Ok(profile.clone())
}
