#!/bin/bash
#
# Build hardened backend and frontend images and verify security evidence.

set -euo pipefail
export TRIVY_DISABLE_TELEMETRY=true TRIVY_SKIP_VERSION_CHECK=true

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
    cleanup_docker_container
  fi
  if [[ -n "${WORK_DIR}" ]]; then
    rm -rf "${WORK_DIR}"
  fi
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
  local cis_jq
  local input=(--input "${image}")
  if [[ "${BUILDER}" == docker ]]; then
    input=(--image-src docker "${image}")
  fi

  scan_vulnerabilities "${cache}" "${reports}" "${service}.image-vulnerabilities" \
    image "${input[@]}" || status=1
  # CIS also scans vulnerabilities. Do not fail twice on warning-only findings.
  trivy --cache-dir "${cache}" image --compliance docker-cis-1.6.0 \
    --ignore-policy scripts/cis_vulnerabilities.rego \
    --skip-version-check --skip-db-update --ignorefile '' --exit-code 1 \
    --format json --no-progress --output "${reports}/${service}.cis-docker.json" \
    --report all --include-non-failures "${input[@]}" || status=1

  # 某些 Trivy 版本只在报告数据里标出 CIS 失败，须同时读取 JSON。
  cis_jq='.ID == "docker-cis-1.6.0" and (.Results | length > 0) and '
  cis_jq+='([.Results[] | .Results[]? | .Misconfigurations[]?
    | select(.Status == "PASS") | .ID] | contains(["DS-0002","DS-0026"])) and '
  cis_jq+='([.Results[] | .Results[]? | .Misconfigurations[]? '
  cis_jq+='| select(.Status == "FAIL")] | length == 0)'
  if ! jq -e "${cis_jq}" "${reports}/${service}.cis-docker.json" >/dev/null; then
    status=1
  fi

  if [[ "${BUILDER}" == apko ]]; then
    audit_apko_image "${service}" "${image}" "${reports}" || status=1
  else
    audit_docker_image "${service}" "${image}" "${reports}" || status=1
  fi
  if ((status != 0)); then
    printf 'Image audit failed: %s\n' "${service}" >&2
  fi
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

  # 4.11 / 4.12: 记录锁文件和所选构建路径，签名并复验。
  local inputs=(backend/Dockerfile frontend/Dockerfile scripts/docker_images.sh)
  local evidence=(audit.pub)
  if [[ "${BUILDER}" == apko ]]; then
    inputs=(packaging/* scripts/apko_archive.py scripts/apko_images.sh)
    evidence+=(blog.rsa.pub)
  fi
  sha256sum "${inputs[@]}" scripts/build_images.sh scripts/audit_image_files.py frontend/pnpm-lock.yaml \
    frontend/gateway/Cargo.lock backend/Cargo.lock \
    >"${reports}/build-inputs.txt"
  openssl genpkey -algorithm ED25519 -out "${key}"
  openssl pkey -in "${key}" -pubout -out "${reports}/audit.pub"
  (
    cd "${reports}"
    sha256sum -- *.json *.txt "${evidence[@]}" >SHA256SUMS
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
  local output="${BLOG_IMAGE_OUTPUT:-artifacts/images}"
  local reports cache service image inventory
  [[ "${tag}" =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}$ ]] || {
    echo 'Invalid BLOG_IMAGE_TAG' >&2
    return 2
  }
  local status=0

  mkdir -p "${reports_root}"
  reports="$(mktemp -d "${reports_root}/run.XXXXXX")"
  WORK_DIR="$(mktemp -d)"
  trap cleanup EXIT
  printf 'Security artifacts: %s\n' "${reports}"

  printf '%s\n' "${BUILDER}" >"${reports}/builder.txt"
  cmp LICENSE backend/LICENSE
  cmp LICENSE frontend/LICENSE
  prepare_inventories "${WORK_DIR}"
  if [[ "${BUILDER}" == apko ]]; then
    source scripts/apko_images.sh
    build_apko_images "${WORK_DIR}" "${reports}" "${tag}"
  else
    source scripts/docker_images.sh
    build_docker_images "${WORK_DIR}" "${reports}"
  fi
  cache="${TRIVY_CACHE_DIR:-${WORK_DIR}/trivy}"
  generate_sboms "${WORK_DIR}" "${reports}" "${cache}"
  for service in backend frontend; do
    printf '%s %s\n' "${service}" "$(cat "${WORK_DIR}/${service}.id")" >>"${reports}/images.txt"
  done

  for inventory in frontend-node pingora-rust backend-rust; do
    scan_vulnerabilities "${cache}" "${reports}" "${inventory}.vulnerabilities" \
      sbom "${reports}/${inventory}.cdx.json" || status=1
  done
  for service in backend frontend; do
    if [[ "${BUILDER}" == apko ]]; then
      image="${WORK_DIR}/blog-${service}.tar"
    else
      image="$(cat "${WORK_DIR}/${service}.id")"
    fi
    audit_service "${service}" "${image}" "${reports}" "${cache}" || status=1
  done

  if ((status != 0)); then
    printf 'Security checks failed. Reports: %s\n' "${reports}" >&2
    return "${status}"
  fi

  sign_reports "${WORK_DIR}" "${reports}"
  if [[ "${BUILDER}" == apko ]]; then
    mkdir -p "${output}"
    cp "${WORK_DIR}"/blog-*.tar "${output}/"
    (cd "${output}" && sha256sum -c -) <"${reports}/archives.txt"
    printf 'OCI archives: %s/blog-{backend,frontend}.tar\n' "${output}"
  else
    tag_docker_images "${WORK_DIR}" "${tag}"
  fi
  printf 'PASS: Trivy and CIS checks (%s). Reports: %s\n' "${BUILDER}" "${reports}"
}

BUILDER="${BLOG_IMAGE_BUILDER:-apko}"
case "$#:${1:-}" in
  0:) ;;
  1:--help | 1:-h)
    echo 'Usage: ./scripts/build_images.sh [--builder apko|docker] (default: apko)'
    exit 0
    ;;
  2:--builder) BUILDER="$2" ;;
  *)
    echo 'Expected --builder apko|docker' >&2
    exit 2
    ;;
esac
case "${BUILDER}" in
  apko | docker) ;;
  *)
    echo "Unsupported image builder: ${BUILDER}" >&2
    exit 2
    ;;
esac
main
