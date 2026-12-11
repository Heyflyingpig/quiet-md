#!/bin/zsh
# An App Store build of Quiet for iOS (docs/mobile/USER-CHECKLIST.md): makes the Xcode project
# from project.yml, archives the Release configuration (the service at api.quiet.md, no desktop
# secret built in) and, with EXPORT=1, exports the .ipa for App Store Connect.
#
#   packaging/ios/archive.sh                 # signed archive: Xcode signed in to the team's account
#   SIGN=0 packaging/ios/archive.sh          # unsigned archive, to check the build alone
#   EXPORT=1 packaging/ios/archive.sh        # then the .ipa in dist/ios-<version>/
#   UPLOAD=1 EXPORT=1 packaging/ios/archive.sh   # and straight to App Store Connect
#
# The export signs in with an App Store Connect API key when ASC_KEY_ID and ASC_ISSUER are set (the
# .p8, base64, from the keychain item quiet-asc-api-key, written to a private temporary folder for
# the export only): Xcode's own account sign-in lapses ("Failed to Use Accounts", 0.2.8).
#
# The build number is the commit count of HEAD (always grows on one branch); BUILD=<n> overrides.
set -e
# The .ipa is made with /usr/bin/rsync, whose other end is the first rsync on PATH: Homebrew's
# (3.x) refuses its -E and the export fails with "Copy failed" (0.2.10).
export PATH=/usr/bin:/bin:/usr/sbin:/sbin:$PATH
here=${0:a:h}
cd $here/../..
command -v xcodegen >/dev/null || { echo "xcodegen is missing: brew install xcodegen" >&2; exit 1 }
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
build=${BUILD:-$(git rev-list --count HEAD)}
out=dist/ios-$version
mkdir -p $out
(cd $here && xcodegen generate --quiet)
archive=$out/Quiet-$version-$build.xcarchive
rm -rf $archive
sign=(); [[ ${SIGN:-1} == 0 ]] && sign=(CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY=)
prov=(); [[ ${SIGN:-1} != 0 ]] && prov=(-allowProvisioningUpdates)
xcodebuild archive -project $here/Quiet.xcodeproj -scheme Quiet -configuration Release \
  -destination 'generic/platform=iOS' -archivePath $archive $prov \
  CURRENT_PROJECT_VERSION=$build MARKETING_VERSION=$version $sign | tee $out/archive.log | grep -E '^\*\*|error:|warning: .*(Info|entitle|sign)' || true
[[ -d $archive/Products/Applications/Quiet.app ]] || { echo "archive failed: see $out/archive.log" >&2; exit 1 }
app=$archive/Products/Applications/Quiet.app
echo "archived $archive ($(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' $app/Info.plist) ($(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' $app/Info.plist)))"
if [[ ${EXPORT:-0} == 1 ]]; then
  opts=$out/ExportOptions.plist
  cp $here/ExportOptions.plist $opts
  [[ ${UPLOAD:-0} == 1 ]] && /usr/libexec/PlistBuddy -c "Add :destination string upload" $opts
  auth=()
  if [[ -n $ASC_KEY_ID && -n $ASC_ISSUER ]]; then
    keys=$(mktemp -d); chmod 700 $keys; trap 'rm -rf $keys' EXIT
    security find-generic-password -s quiet-asc-api-key -w | base64 -d > $keys/AuthKey_$ASC_KEY_ID.p8
    auth=(-authenticationKeyPath $keys/AuthKey_$ASC_KEY_ID.p8 -authenticationKeyID $ASC_KEY_ID -authenticationKeyIssuerID $ASC_ISSUER)
  fi
  xcodebuild -exportArchive -archivePath $archive -exportOptionsPlist $opts -exportPath $out -allowProvisioningUpdates $auth
  echo "exported to $out"
fi
