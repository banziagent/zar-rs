#!/bin/sh
set -eu

if [ "$#" -gt 1 ]; then
  echo "Usage: $0 [package-version]" >&2
  exit 1
fi

PACKAGE_VERSION=${1:-$(dotnet msbuild bindings/csharpzarlib/ZarLib/ZarLib.csproj -getProperty:PackageVersion)}
: "${NUGET_API_KEY:?Set NUGET_API_KEY to a NuGet.org API key}"

dotnet pack bindings/csharpzarlib/ZarLib/ZarLib.csproj -c Release \
  -p:PackageVersion="$PACKAGE_VERSION" \
  -o artifacts

dotnet nuget push artifacts/*.nupkg \
  --api-key "$NUGET_API_KEY" \
  --source https://api.nuget.org/v3/index.json
