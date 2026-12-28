# Sourced by the builder and publisher. Derive both URLs from GitLab's project
# endpoint so the signing job never takes an upload destination from the XML.
: "${CI_API_V4_URL:?Set the GitLab HTTPS API v4 URL}"
: "${CI_PROJECT_ID:?Set the numeric GitLab project ID}"
: "${ARKE_BUILD_NUMBER:?Set the pipeline build number}"
channel=${ARKE_UPDATE_CHANNEL:-nightly}
arch=$(uname -m)
api=${CI_API_V4_URL%/}
if [[ ! $api =~ ^https://[a-zA-Z0-9.-]+(:[0-9]+)?(/[a-zA-Z0-9._~-]+)*/api/v4$ ||
      ! $CI_PROJECT_ID =~ ^[1-9][0-9]*$ ||
      ! $ARKE_BUILD_NUMBER =~ ^[1-9][0-9]*$ ||
      ! $channel =~ ^(stable|nightly)$ ]]; then
    echo "Expected a GitLab HTTPS API v4 URL, positive project/build numbers and stable/nightly channel" >&2
    exit 2
fi
package="$api/projects/$CI_PROJECT_ID/packages/generic/arke-macos-$channel-$arch"
export ARKE_FEED_URL="$package-feed/1.0.0/appcast.xml"
prefix="$package/0.0.$ARKE_BUILD_NUMBER/"
