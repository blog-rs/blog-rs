#!/bin/bash
#
# Build hardened backend and frontend images and verify security evidence.

set -euo pipefail

CONTAINER_TO_CLEAN=''
WORK_DIR=''

#######################################
# Removes temporary build containers and scratch directories on exit.
# Globals:
#   CONTAINER_TO_CLEAN
#   WORK_DIR
# Arguments:
#   None
#######################################
cleanup() {
  if [[ -n "${CONTAINER_TO_CLEAN}" ]]; then
    docker rm "${CONTAINER_TO_CLEAN}" >/dev/null
  fi
  if [[ -n "${WORK_DIR}" ]]; then
    rm -rf "${WORK_DIR}"
  fi
}

#######################################
# Verify the compiler stages. The compatibility runtime stages are not built.
#######################################
verify_build_inputs() {
  local reports="$1"
  local reference digest

  cmp LICENSE backend/LICENSE
  cmp LICENSE frontend/LICENSE
  awk 'FNR == 1 { runtime = 0 }
    $1 == "FROM" && $4 == "artifacts" { runtime = 1 }
    !runtime && $1 == "FROM" && $2 ~ /\// { print $2 }' \
    backend/Dockerfile frontend/Dockerfile | sort -u >"${reports}/base-images.txt"
  test "$(wc -l <"${reports}/base-images.txt")" -eq 2
  while IFS= read -r reference; do
    case "${reference}" in
      docker.io/library/node:* | docker.io/library/rust:*) ;;
      *) return 1 ;;
    esac
    [[ "${reference##*@}" =~ ^sha256:[a-f0-9]{64}$ ]]
    digest="$(docker buildx imagetools inspect "${reference}" --format '{{.Manifest.Digest}}')"
    test "${digest}" = "${reference##*@}"
  done <"${reports}/base-images.txt"
  echo 'f0031424cf46f7db780ce63a45f0fd6aa6f85f601e6bb3b7a91fe3d4d5b7d2cc  packaging/wolfi-signing.rsa.pub' \
    | sha256sum -c -
  melange version >"${reports}/melange-version.txt"
  apko version >"${reports}/apko-version.txt"
}

#######################################
# Copies lockfiles used for image builds into the SBOM inventory tree.
# Globals:
#   None
# Arguments:
#   Work directory path.
#######################################
prepare_inventories() {
  local work="$1"

  mkdir -p "${work}/inventory/frontend-node" \
    "${work}/inventory/pingora-rust" \
    "${work}/inventory/backend-rust"
  cp frontend/package.json frontend/pnpm-lock.yaml \
    "${work}/inventory/frontend-node/"
  cp frontend/gateway/Cargo.toml frontend/gateway/Cargo.lock \
    "${work}/inventory/pingora-rust/"
  cp backend/Cargo.toml backend/Cargo.lock "${work}/inventory/backend-rust/"
}

#######################################
# Export static Linux binaries and site files, without the local runtime stages.
# Globals:
#   BLOG_ALLOW_EMPTY_SITE
#   BLOG_API_ORIGIN
#   BLOG_DATA_SOURCE
#   BLOG_ENV
#   BLOG_SITE_URL
#   CARGO_PROFILE_RELEASE_CODEGEN_UNITS
#   CARGO_PROFILE_RELEASE_LTO
#   NPM_REGISTRY
# Arguments:
#   Work directory path.
#######################################
compile_assets() {
  local work="$1"
  local lto="${CARGO_PROFILE_RELEASE_LTO:-thin}"
  local codegen="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-1}"
  local registry="${NPM_REGISTRY:-https://registry.npmmirror.com}"

  docker build --pull --target artifacts --output "type=local,dest=${work}/src/backend" \
    --build-arg "CARGO_PROFILE_RELEASE_LTO=${lto}" \
    --build-arg "CARGO_PROFILE_RELEASE_CODEGEN_UNITS=${codegen}" backend
  docker build --pull --target artifacts --output "type=local,dest=${work}/src/frontend" \
    --build-arg "BLOG_DATA_SOURCE=${BLOG_DATA_SOURCE:-api}" \
    --build-arg "BLOG_ENV=${BLOG_ENV:-prod}" \
    --build-arg "BLOG_SITE_URL=${BLOG_SITE_URL:-}" \
    --build-arg "BLOG_API_ORIGIN=${BLOG_API_ORIGIN:-}" \
    --build-arg "BLOG_ALLOW_EMPTY_SITE=${BLOG_ALLOW_EMPTY_SITE:-false}" \
    --build-arg "NPM_REGISTRY=${registry}" frontend
}

#######################################
# Sign the two APKs and their index outside Melange's source directory.
#######################################
package_assets() {
  local work="$1" reports="$2" arch="$3"
  local key="${work}/blog.rsa"
  local packages="${work}/packages"
  local source="https://github.com/${GITHUB_REPOSITORY:-blog-rs/blog-rs}"

  melange keygen "${key}"
  melange build packaging/melange.yaml --namespace wolfi --runner docker --arch "${arch}" \
    --source-dir "${work}/src" --cache-dir "${work}/melange-cache" \
    --out-dir "${packages}" --signing-key "${key}" \
    --git-commit "$(git rev-parse HEAD)" --git-repo-url "${source}" \
    --keyring-append packaging/wolfi-signing.rsa.pub
  cp "${key}.pub" "${reports}/blog.rsa.pub"
  (cd "${packages}/${arch}" && sha256sum -- *.apk APKINDEX.tar.gz) >"${reports}/packages.txt"
}

#######################################
# Load without tags. Only assign the requested tags after all Trivy checks.
#######################################
assemble_image() {
  local work="$1" reports="$2" arch="$3" service="$4"
  local source="https://github.com/${GITHUB_REPOSITORY:-blog-rs/blog-rs}"
  local image

  mkdir -p "${work}/${service}"
  apko build "packaging/${service}.apko.yaml" "blog-${service}:build" \
    "${work}/${service}.tar" --arch "${arch}" --vcs=false \
    --annotations "org.opencontainers.image.source:${source}" \
    --build-repository-append "${work}/packages" \
    --keyring-append packaging/wolfi-signing.rsa.pub \
    --keyring-append "${work}/blog.rsa.pub" --sbom-path "${work}/${service}"
  cp "${work}/${service}/sbom-${arch}.spdx.json" "${reports}/${service}.apko.spdx.json"
  python3 scripts/apko_docker.py "${work}" "${service}" >"${reports}/${service}.apko-layers.json"
  image="$(docker load -i "${work}/${service}.docker.tar" | awk '/^Loaded image ID:/ {print $4}')"
  [[ "${image}" =~ ^sha256:[a-f0-9]{64}$ ]]
  printf '%s\n' "${image}" >"${work}/${service}.id"
}

#######################################
# Build on the Docker host architecture (linux/amd64 on the release runner).
#######################################
build_images() {
  local work="$1" reports="$2" arch
  case "$(docker info --format '{{.Architecture}}')" in
    arm64 | aarch64) arch=aarch64 ;;
    amd64 | x86_64) arch=x86_64 ;;
    *)
      echo 'Unsupported Docker architecture' >&2
      return 1
      ;;
  esac
  compile_assets "${work}"
  if [[ -z "${DOCKER_HOST:-}" ]]; then
    DOCKER_HOST="$(docker context inspect --format '{{.Endpoints.docker.Host}}')"
    export DOCKER_HOST
  fi
  package_assets "${work}" "${reports}" "${arch}"
  assemble_image "${work}" "${reports}" "${arch}" backend
  assemble_image "${work}" "${reports}" "${arch}" frontend
}

#######################################
# Generates CycloneDX SBOMs from verified lockfiles and downloads Trivy DB.
# Globals:
#   None
# Arguments:
#   Work directory path, reports directory path, Trivy cache directory path.
#######################################
generate_sboms() {
  local work="$1"
  local reports="$2"
  local cache="$3"
  local file inventory
  local trivy_cmd=(trivy --cache-dir "${cache}")

  for file in package.json pnpm-lock.yaml; do
    cmp "frontend/${file}" "${work}/inventory/frontend-node/${file}"
  done
  for file in Cargo.toml Cargo.lock; do
    cmp "frontend/gateway/${file}" "${work}/inventory/pingora-rust/${file}"
    cmp "backend/${file}" "${work}/inventory/backend-rust/${file}"
  done
  for inventory in frontend-node pingora-rust backend-rust; do
    "${trivy_cmd[@]}" fs --skip-version-check --include-dev-deps \
      --format cyclonedx --output "${reports}/${inventory}.cdx.json" \
      "${work}/inventory/${inventory}"
  done

  jq -e 'any(.components[]; (.purl // "") | startswith("pkg:npm/"))' \
    "${reports}/frontend-node.cdx.json" >/dev/null
  jq -e 'any(.components[]; (.purl // "") | startswith("pkg:cargo/pingora@"))' \
    "${reports}/pingora-rust.cdx.json" >/dev/null
  jq -e 'any(.components[]; (.purl // "") | startswith("pkg:cargo/"))' \
    "${reports}/backend-rust.cdx.json" >/dev/null

  "${trivy_cmd[@]}" image --skip-version-check --download-db-only \
    --no-progress --timeout 10m \
    --db-repository ghcr.io/aquasecurity/trivy-db:2 \
    --db-repository mirror.gcr.io/aquasec/trivy-db:2
  cp "${cache}/db/metadata.json" "${reports}/trivy-db.json"
}

#######################################
# Scans the full vulnerability inventory before applying the severity policy.
# Globals:
#   None
# Arguments:
#   Trivy cache directory, report output path prefix, and Trivy subcommand args.
# Returns:
#   Nonzero for blocking vulnerabilities, scanner or report errors.
#######################################
scan_vulnerabilities() {
  local cache="$1"
  local reports="$2"
  local path="$3"
  shift 3

  if ! trivy --cache-dir "${cache}" "$@" --scanners vuln --skip-version-check \
    --skip-db-update --ignorefile '' --exit-code 0 --format json \
    --no-progress --output "${reports}/${path}.json"; then
    printf 'Failed: %s\n' "${path}" >&2
    return 1
  fi
  python3 scripts/vulnerability_gate.py trivy "${reports}/${path}.json"
}

#######################################
# Runs Trivy vulnerability/CIS scans and filesystem audit for one service.
# Globals:
#   CONTAINER_TO_CLEAN
# Arguments:
#   Service name, image ID, reports directory, Trivy cache directory.
# Returns:
#   Nonzero if any scan, base layer check, package check, or file audit fails.
#######################################
audit_service() {
  local service="$1"
  local image="$2"
  local reports="$3"
  local cache="$4"
  local status=0
  local entrypoint
  local cis_jq pkg_jq

  scan_vulnerabilities "${cache}" "${reports}" "${service}.image-vulnerabilities" \
    image --image-src docker "${image}" || status=1
  # CIS also scans vulnerabilities. Do not fail twice on warning-only findings.
  trivy --cache-dir "${cache}" image --image-src docker --compliance docker-cis-1.6.0 \
    --ignore-policy scripts/cis_vulnerabilities.rego \
    --skip-version-check --skip-db-update --ignorefile '' --exit-code 1 \
    --format json --no-progress --output "${reports}/${service}.cis-docker.json" \
    --report all --include-non-failures "${image}" || status=1

  # 某些 Trivy 版本只在报告数据里标出 CIS 失败，须同时读取 JSON。
  cis_jq='.ID == "docker-cis-1.6.0" and (.Results | length > 0) and '
  cis_jq+='([.Results[] | .Results[]? | .Misconfigurations[]?
    | select(.Status == "PASS") | .ID] | contains(["DS-0002","DS-0026"])) and '
  cis_jq+='([.Results[] | .Results[]? | .Misconfigurations[]? '
  cis_jq+='| select(.Status == "FAIL")] | length == 0)'
  if ! jq -e "${cis_jq}" "${reports}/${service}.cis-docker.json" >/dev/null; then
    status=1
  fi

  # 4.2 / 4.3 / 4.8: 验证真实镜像层、运行包清单及最终文件系统权限。
  docker image inspect "${image}" >"${reports}/${service}.image-inspect.json"
  jq -e --slurpfile base "${reports}/${service}.apko-layers.json" \
    '.[0] | (.RootFS.Layers == $base[0] and (.RootFS.Layers | length == 1)
      and .Config.Healthcheck.Test == ["CMD", .Config.Entrypoint[0], "--healthcheck"]
      and .Config.ExposedPorts == {"8080/tcp": {}})' \
    "${reports}/${service}.image-inspect.json" >/dev/null || status=1

  # shellcheck disable=SC2016  # $expected and $service are jq variables.
  pkg_jq='[.Results[] | select(.Class == "os-pkgs" and .Type == "wolfi")
    | .Packages[]] | (map(.Name) | sort) == ["blog-" + $service, "ca-certificates-bundle", "tzdata", "wolfi-baselayout"]
    and (map(.Name + "=" + .Version) | sort) == ($expected | split("\n") | sort)'
  if ! jq -e --arg service "${service}" --arg expected "$(awk '$1 == "-" && $2 ~ /=/ {print $2}' "packaging/${service}.apko.yaml")" \
    "${pkg_jq}" "${reports}/${service}.image-vulnerabilities.json" >/dev/null; then
    printf 'Unexpected runtime package inventory: %s\n' "${service}" >&2
    status=1
  fi

  entrypoint="$(
    jq -er '.[0].Config.Entrypoint[0]' \
      "${reports}/${service}.image-inspect.json"
  )"
  CONTAINER_TO_CLEAN="$(docker create "${image}")"
  if ! docker export "${CONTAINER_TO_CLEAN}" \
    | python3 scripts/audit_image_files.py "${entrypoint}" \
      >"${reports}/${service}.filesystem-audit.json"; then
    printf 'Filesystem audit failed: %s\n' "${service}" >&2
    status=1
  fi
  docker rm "${CONTAINER_TO_CLEAN}" >/dev/null
  CONTAINER_TO_CLEAN=''
  return "${status}"
}

#######################################
# Records build input hashes and creates/verifies an Ed25519 report signature.
# Globals:
#   None
# Arguments:
#   Work directory path and reports directory path.
#######################################
sign_reports() {
  local work="$1"
  local reports="$2"
  local key="${work}/audit.key"

  # 4.11 / 4.12: 锁文件与 Dockerfile 校验值绑定证据，签名在本地生成并复验。
  sha256sum frontend/Dockerfile backend/Dockerfile frontend/pnpm-lock.yaml \
    frontend/gateway/Cargo.lock backend/Cargo.lock packaging/* scripts/apko_docker.py \
    >"${reports}/build-inputs.txt"
  openssl genpkey -algorithm ED25519 -out "${key}"
  openssl pkey -in "${key}" -pubout -out "${reports}/audit.pub"
  (
    cd "${reports}"
    sha256sum -- *.json *.txt blog.rsa.pub >SHA256SUMS
    openssl pkeyutl -sign -rawin -inkey "${key}" \
      -in SHA256SUMS -out SHA256SUMS.sig
    openssl pkeyutl -verify -rawin -pubin -inkey audit.pub \
      -in SHA256SUMS -sigfile SHA256SUMS.sig
    sha256sum -c SHA256SUMS
  ) >"${reports}/signature-verification.log"
}

#######################################
# Orchestrates verified builds, security scans, audits, and signing.
# Globals:
#   BLOG_IMAGE_TAG
#   BLOG_SECURITY_OUTPUT
#   TRIVY_CACHE_DIR
#   WORK_DIR
# Arguments:
#   None
#######################################
main() {
  cd "$(dirname "${BASH_SOURCE[0]}")/.."
  local tag="${BLOG_IMAGE_TAG:-local}"
  local reports_root="${BLOG_SECURITY_OUTPUT:-artifacts/image-security}"
  local reports cache backend_id frontend_id inventory
  local status=0

  mkdir -p "${reports_root}"
  reports="$(mktemp -d "${reports_root}/run.XXXXXX")"
  WORK_DIR="$(mktemp -d)"
  trap cleanup EXIT
  printf 'Security artifacts: %s\n' "${reports}"

  verify_build_inputs "${reports}"
  prepare_inventories "${WORK_DIR}"
  build_images "${WORK_DIR}" "${reports}"

  backend_id="$(cat "${WORK_DIR}/backend.id")"
  frontend_id="$(cat "${WORK_DIR}/frontend.id")"
  cache="${TRIVY_CACHE_DIR:-${WORK_DIR}/trivy}"

  # 镜像不包含包管理器，使用实际参与构建的锁文件在宿主机生成清单。
  generate_sboms "${WORK_DIR}" "${reports}" "${cache}"
  docker image inspect --format '{{.Id}} {{.Os}}/{{.Architecture}}' \
    "${backend_id}" "${frontend_id}" >"${reports}/images.txt"

  for inventory in frontend-node pingora-rust backend-rust; do
    scan_vulnerabilities "${cache}" "${reports}" "${inventory}.vulnerabilities" \
      sbom "${reports}/${inventory}.cdx.json" || status=1
  done
  audit_service backend "${backend_id}" "${reports}" "${cache}" || status=1
  audit_service frontend "${frontend_id}" "${reports}" "${cache}" || status=1

  if ((status != 0)); then
    printf 'Security checks failed. Reports: %s\n' "${reports}" >&2
    return "${status}"
  fi

  sign_reports "${WORK_DIR}" "${reports}"
  docker tag "${backend_id}" "blog-backend:${tag}"
  docker tag "${frontend_id}" "blog-frontend:${tag}"
  printf 'PASS: Trivy and local CIS evidence for blog-backend:%s and blog-frontend:%s. Reports: %s\n' \
    "${tag}" "${tag}" "${reports}"
}

main "$@"
