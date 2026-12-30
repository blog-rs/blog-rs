#!/bin/bash
# Native Linux builder. Only the whitelisted sources enter the build sandbox.

prepare_sources() {
  local src="$1"
  mkdir -p "${src}/backend" "${src}/frontend/gateway"
  cp -R backend/{src,migrations,examples,Cargo.lock,Cargo.toml,LICENSE} "${src}/backend/"
  cp -R frontend/{src,public,fixtures,LICENSE,astro.config.mjs,tsconfig.json} \
    frontend/{pnpm-lock.yaml,pnpm-workspace.yaml,.npmrc,package.json} "${src}/frontend/"
  cp -R frontend/gateway/{src,Cargo.lock,Cargo.toml} "${src}/frontend/gateway/"
  # Quote values as POSIX shell literals. Do not record site URLs in the APK.
  python3 - >"${src}/build.env" <<'PY'
import os
import shlex

for name, default in {
    "BLOG_DATA_SOURCE": "api",
    "BLOG_ENV": "prod",
    "BLOG_SITE_URL": "",
    "BLOG_API_ORIGIN": "",
    "BLOG_ALLOW_EMPTY_SITE": "false",
    "CARGO_PROFILE_RELEASE_LTO": "thin",
    "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "1",
    "NPM_REGISTRY": "https://registry.npmmirror.com",
}.items():
    print(f"export {name}={shlex.quote(os.getenv(name) or default)}")
PY
}

# Keep the raw bearer credential out of the source tree, the Melange
# environment (archived in APK metadata) and the package runner. Only the
# freshly rendered public site is staged with the whitelisted sources.
prepare_authenticated_site() {
  local work="$1"
  if [[ -z "${BLOG_CI_TOKEN:-}" || "${BLOG_DATA_SOURCE:-api}" != api ]]; then
    return 0
  fi
  local registry="${NPM_REGISTRY:-https://registry.npmmirror.com}"
  cp -R "${work}/src/frontend" "${work}/site"
  (
    cd "${work}/site" || exit 1
    node -e 'if (Number(process.versions.node.split(".")[0]) < 22) process.exit(1)'
    if [[ "$(env -u BLOG_CI_TOKEN pnpm --version)" != 10.34.9 ]]; then
      echo 'Authenticated site builds require pnpm 10.34.9 on the build host.' >&2
      exit 1
    fi
    env -u BLOG_CI_TOKEN pnpm install --frozen-lockfile --registry="${registry}"
    ASTRO_TELEMETRY_DISABLED=1 BLOG_ENV="${BLOG_ENV:-prod}" pnpm build
    test -s dist/sitemap-index.xml
    python3 - <<'PYTHON'
import os
import pathlib

token = os.environ["BLOG_CI_TOKEN"].encode()
for asset in pathlib.Path("dist").rglob("*"):
    if asset.is_symlink() or (asset.is_file() and token in asset.read_bytes()):
        raise SystemExit("Unexpected credential or symlink in the generated site")
PYTHON
    mv dist ../src/frontend/ci-site
  )
}

build_apko_images() {
  local work="$1" reports="$2" tag="$3" arch service
  local source="https://github.com/${GITHUB_REPOSITORY:-blog-rs/blog-rs}"
  local key="${work}/blog.rsa" packages="${work}/packages"

  case "$(uname -s)-$(uname -m)" in
    Linux-aarch64) arch=aarch64 ;;
    Linux-x86_64) arch=x86_64 ;;
    *)
      echo 'apko mode needs Linux amd64/arm64 with Bubblewrap. Use a Linux VM or --builder docker.' >&2
      return 1
      ;;
  esac
  command -v bwrap >/dev/null || {
    echo 'Install bubblewrap for apko mode.' >&2
    return 1
  }
  echo 'f0031424cf46f7db780ce63a45f0fd6aa6f85f601e6bb3b7a91fe3d4d5b7d2cc  packaging/wolfi-signing.rsa.pub' \
    | sha256sum -c -
  melange version >"${reports}/melange-version.txt"
  apko version >"${reports}/apko-version.txt"
  prepare_sources "${work}/src"
  prepare_authenticated_site "${work}"
  unset BLOG_CI_TOKEN
  melange keygen "${key}"
  melange build packaging/melange.yaml --namespace wolfi --runner bubblewrap --arch "${arch}" \
    --source-dir "${work}/src" --cache-dir "${work}/melange-cache" \
    --out-dir "${packages}" --signing-key "${key}" \
    --git-commit "$(git rev-parse HEAD)" --git-repo-url "${source}"
  cp "${key}.pub" "${reports}/blog.rsa.pub"
  (cd "${packages}/${arch}" && sha256sum -- *.apk APKINDEX.tar.gz) >"${reports}/packages.txt"

  for service in backend frontend; do
    mkdir -p "${work}/${service}"
    apko build "packaging/${service}.apko.yaml" "blog-${service}:build" \
      "${work}/${service}.tar" --arch "${arch}" --vcs=false \
      --annotations "org.opencontainers.image.source:${source}" \
      --build-repository-append "${packages}" \
      --keyring-append packaging/wolfi-signing.rsa.pub \
      --keyring-append "${key}.pub" --sbom-path "${work}/${service}"
    cp "${work}/${service}/sbom-${arch}.spdx.json" "${reports}/${service}.apko.spdx.json"
    python3 scripts/apko_archive.py "${work}" "${service}" "${tag}" >"${work}/${service}.id"
  done
  (cd "${work}" && sha256sum blog-*.tar) >"${reports}/archives.txt"
}

audit_apko_image() {
  local service="$1" archive="$2" reports="$3" expected config layer entrypoint
  expected="$(awk '$1 == "-" && $2 ~ /=/ {print $2}' "packaging/${service}.apko.yaml")" || return 1
  jq -e --arg service "${service}" --arg expected "${expected}" \
    '[.Results[] | select(.Class == "os-pkgs" and .Type == "wolfi") | .Packages[]]
      | (map(.Name) | sort) == ["blog-" + $service, "ca-certificates-bundle", "tzdata", "wolfi-baselayout"]
      and (map(.Name + "=" + .Version) | sort) == ($expected | split("\n") | sort)' \
    "${reports}/${service}.image-vulnerabilities.json" >/dev/null || return 1
  config="$(tar -xOf "${archive}" manifest.json | jq -er '.[0].Config')" || return 1
  layer="$(tar -xOf "${archive}" manifest.json | jq -er '.[0].Layers[0]')" || return 1
  tar -xOf "${archive}" "${config}" >"${reports}/${service}.image-inspect.json" || return 1
  entrypoint="$(jq -er '.config.Entrypoint[0]' "${reports}/${service}.image-inspect.json")" || return 1
  tar -xOf "${archive}" "${layer}" | python3 scripts/audit_image_files.py "${entrypoint}" \
    >"${reports}/${service}.filesystem-audit.json"
}
