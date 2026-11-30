#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
usage: app-distribution.sh

Builds the Android release of the phone app for phones (arm64-v8a), signs it
with the upload key, and distributes it through Firebase App Distribution to
the tester group phones. The workflow app-distribution.yml runs it on main.

It reads these from the environment, as the app-distribution GitHub
Environment holds them:
  GOOGLE_SERVICES_JSON              the app's google-services.json
  ANDROID_UPLOAD_KEYSTORE           the upload keystore, base64 (PKCS12)
  ANDROID_UPLOAD_KEYSTORE_PASSWORD  its password, for the store and the key
  FIREBASE_SERVICE_ACCOUNT          a service account JSON key that may
                                    release in App Distribution
The versionCode is the count of commits on HEAD, so it needs full history.
EOF
}

[[ $# -eq 0 ]] || { usage >&2; exit 2; }

APP_ID=1:904625543777:android:25a56f054db9a054d42820
PROJECT_NUMBER=904625543777
GROUP=phones
KEY_ALIAS=attn-upload
KEY_CERT_SHA256=4c6996ba64faf73da937d7cf74bf405e432b2286900884fe4b94e5a98b50932b
API=https://firebaseappdistribution.googleapis.com
# Tripwire. The first upload, versionCode 7207 (run 46353658439), processed in 5 s.
UPLOAD_PROCESSING_LIMIT_SECONDS=900
APP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

for name in GOOGLE_SERVICES_JSON ANDROID_UPLOAD_KEYSTORE ANDROID_UPLOAD_KEYSTORE_PASSWORD FIREBASE_SERVICE_ACCOUNT; do
  [[ -n "${!name:-}" ]] || { echo "app-distribution: ${name} is not set" >&2; exit 1; }
done

step() { printf '\n== %s\n' "$*"; }

SECRETS_DIR="$(mktemp -d)"
trap 'rm -rf "${SECRETS_DIR}"' EXIT

step "Build number"
BUILD_NUMBER="$(git -C "${APP_DIR}" rev-list --count HEAD)"
NOTES="$(git -C "${APP_DIR}" log -1 --format='%h %s')"
echo "versionCode ${BUILD_NUMBER}: ${NOTES}"

step "Prebuild"
printf '%s' "${GOOGLE_SERVICES_JSON}" >"${APP_DIR}/google-services.json"
(cd "${APP_DIR}" && ATTN_ANDROID_VERSION_CODE="${BUILD_NUMBER}" CI=1 pnpm exec expo prebuild --platform android --clean --no-install)

step "Build and sign"
printf '%s' "${ANDROID_UPLOAD_KEYSTORE}" | base64 -d >"${SECRETS_DIR}/upload.p12"
(cd "${APP_DIR}/android" && ./gradlew assembleRelease \
  -PreactNativeArchitectures=arm64-v8a \
  -Pandroid.injected.signing.store.file="${SECRETS_DIR}/upload.p12" \
  -Pandroid.injected.signing.store.password="${ANDROID_UPLOAD_KEYSTORE_PASSWORD}" \
  -Pandroid.injected.signing.key.alias="${KEY_ALIAS}" \
  -Pandroid.injected.signing.key.password="${ANDROID_UPLOAD_KEYSTORE_PASSWORD}")
APK="${APP_DIR}/android/app/build/outputs/apk/release/app-release.apk"
BUILD_TOOLS="${ANDROID_HOME}/build-tools/$(ls "${ANDROID_HOME}/build-tools" | sort -V | tail -1)"
SIGNER="$("${BUILD_TOOLS}/apksigner" verify --print-certs "${APK}" | sed -n 's/^.*Signer.*certificate SHA-256 digest: //p' | head -1)"
[[ "${SIGNER}" == "${KEY_CERT_SHA256}" ]] || { echo "app-distribution: the APK is signed by ${SIGNER:-no certificate}, not the ${KEY_ALIAS} key" >&2; exit 1; }
BUILT_CODE="$("${BUILD_TOOLS}/aapt2" dump badging "${APK}" | sed -n "s/.*versionCode='\([0-9]*\)'.*/\1/p")"
[[ "${BUILT_CODE}" == "${BUILD_NUMBER}" ]] || { echo "app-distribution: the APK is versionCode ${BUILT_CODE}, not ${BUILD_NUMBER}: prebuild did not take ATTN_ANDROID_VERSION_CODE" >&2; exit 1; }

step "Access token"
b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
jq -r .private_key <<<"${FIREBASE_SERVICE_ACCOUNT}" >"${SECRETS_DIR}/service-account.pem"
now="$(date +%s)"
header="$(printf '{"alg":"RS256","typ":"JWT"}' | b64url)"
claims="$(jq -cn --arg iss "$(jq -r .client_email <<<"${FIREBASE_SERVICE_ACCOUNT}")" --argjson iat "${now}" \
  '{iss: $iss, scope: "https://www.googleapis.com/auth/cloud-platform", aud: "https://oauth2.googleapis.com/token", iat: $iat, exp: ($iat + 3600)}' | b64url)"
signature="$(printf '%s.%s' "${header}" "${claims}" | openssl dgst -sha256 -sign "${SECRETS_DIR}/service-account.pem" | b64url)"
TOKEN="$(curl -sS --fail-with-body https://oauth2.googleapis.com/token \
  -d grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer \
  -d assertion="${header}.${claims}.${signature}" | jq -r .access_token)"

api() { curl -sS --fail-with-body -H "Authorization: Bearer ${TOKEN}" "$@"; }

step "Upload"
operation="$(api -H 'Content-Type: application/octet-stream' -H 'X-Goog-Upload-Protocol: raw' -H "X-Goog-Upload-File-Name: attn-${BUILD_NUMBER}.apk" \
  --data-binary @"${APK}" "${API}/upload/v1/projects/${PROJECT_NUMBER}/apps/${APP_ID}/releases:upload" | jq -r .name)"
started="$(date +%s)"
until result="$(api "${API}/v1/${operation}")" && [[ "$(jq -r '.done // false' <<<"${result}")" == true ]]; do
  (( $(date +%s) - started < UPLOAD_PROCESSING_LIMIT_SECONDS )) || { echo "app-distribution: the upload was still processing after ${UPLOAD_PROCESSING_LIMIT_SECONDS}s" >&2; exit 1; }
  sleep 2
done
if jq -e .error <<<"${result}" >/dev/null; then
  echo "app-distribution: App Distribution refused the upload: $(jq -c .error <<<"${result}")" >&2
  exit 1
fi
release="$(jq -r .response.release.name <<<"${result}")"
echo "$(jq -r .response.result <<<"${result}") ${release} after $(( $(date +%s) - started ))s"

step "Distribute to ${GROUP}"
api -X PATCH -H 'Content-Type: application/json' "${API}/v1/${release}?updateMask=release_notes.text" \
  -d "$(jq -n --arg text "${NOTES}" '{releaseNotes: {text: $text}}')" >/dev/null
api -X POST -H 'Content-Type: application/json' "${API}/v1/${release}:distribute" \
  -d "$(jq -n --arg group "${GROUP}" '{groupAliases: [$group]}')" >/dev/null
echo "Distributed versionCode ${BUILD_NUMBER} to ${GROUP}."
