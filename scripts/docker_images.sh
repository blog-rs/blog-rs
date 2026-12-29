#!/bin/bash
# Dockerfile builder and Distroless audits, sourced only in Docker mode.

verify_base_images() {
  local reports="$1"
  local reference digest base frontend_base backend_base
  local oidc_issuer='https://accounts.google.com'
  local oidc_identity='keyless@distroless.iam.gserviceaccount.com'

  # 4.2 / 4.5: 仅使用固定摘要的官方基座，运行基座还须通过 Sigstore 发布者验签。
  awk '$1 == "FROM" && $2 ~ /\// { print $2 }' \
    backend/Dockerfile frontend/Dockerfile \
    | sort -u >"${reports}/base-images.txt"

  frontend_base="$(
    awk '$1 == "FROM" && $2 ~ /^gcr\.io\/distroless\// { print $2 }' \
      frontend/Dockerfile
  )"
  backend_base="$(
    awk '$1 == "FROM" && $2 ~ /^gcr\.io\/distroless\// { print $2 }' \
      backend/Dockerfile
  )"
  test "${frontend_base}" = "${backend_base}"
  base="${frontend_base}"

  while IFS= read -r reference; do
    case "${reference}" in
      docker.io/library/node:* | docker.io/library/rust:* | \
        gcr.io/distroless/static-debian13:nonroot@*) ;;
      *)
        printf 'Unapproved base image: %s\n' "${reference}" >&2
        return 1
        ;;
    esac
    [[ "${reference##*@}" =~ ^sha256:[a-f0-9]{64}$ ]]
    digest="$(
      docker buildx imagetools inspect "${reference}" \
        --format '{{.Manifest.Digest}}'
    )"
    test "${digest}" = "${reference##*@}"
  done <"${reports}/base-images.txt"

  cosign verify --certificate-oidc-issuer "${oidc_issuer}" \
    --certificate-identity "${oidc_identity}" "${base}" \
    >"${reports}/distroless-signature.json"
  docker pull "${base}"
  docker image inspect --format '{{json .RootFS.Layers}}' "${base}" \
    >"${reports}/distroless-rootfs.json"
}

build_docker_images() {
  local work="$1" reports="$2"
  verify_base_images "${reports}"
  local lto="${CARGO_PROFILE_RELEASE_LTO:-thin}"
  local codegen="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-1}"
  local registry="${NPM_REGISTRY:-https://registry.npmmirror.com}"
  local source="https://github.com/${GITHUB_REPOSITORY:-blog-rs/blog-rs}"

  local version
  version="$(jq -er .version frontend/package.json)"
  docker build --pull --iidfile "${work}/backend.id" \
    --label "org.opencontainers.image.version=${version}" \
    --label "org.opencontainers.image.source=${source}" \
    --build-arg "CARGO_PROFILE_RELEASE_LTO=${lto}" \
    --build-arg "CARGO_PROFILE_RELEASE_CODEGEN_UNITS=${codegen}" backend
  local frontend_args=(--pull)
  if [[ -n "${BLOG_CI_TOKEN:-}" && "${BLOG_DATA_SOURCE:-api}" == api ]]; then
    frontend_args+=(--secret "id=blog_ci_token,env=BLOG_CI_TOKEN")
  fi
  docker build "${frontend_args[@]}" --iidfile "${work}/frontend.id" \
    --label "org.opencontainers.image.version=${version}" \
    --label "org.opencontainers.image.source=${source}" \
    --build-arg "BLOG_DATA_SOURCE=${BLOG_DATA_SOURCE:-api}" \
    --build-arg "BLOG_ENV=${BLOG_ENV:-prod}" \
    --build-arg "BLOG_SITE_URL=${BLOG_SITE_URL:-}" \
    --build-arg "BLOG_API_ORIGIN=${BLOG_API_ORIGIN:-}" \
    --build-arg "BLOG_ALLOW_EMPTY_SITE=${BLOG_ALLOW_EMPTY_SITE:-false}" \
    --build-arg "NPM_REGISTRY=${registry}" frontend
}

# Verify the signed base layers and Debian inventory before exporting the rootfs.
audit_docker_image() {
  local service="$1" image="$2" reports="$3" entrypoint
  local inspect="${reports}/${service}.image-inspect.json"
  docker image inspect "${image}" >"${inspect}" || return 1
  jq -e --slurpfile base "${reports}/distroless-rootfs.json" \
    '.[0] | (($base[0] | length) > 0 and .RootFS.Layers[0:($base[0] | length)] == $base[0]
      and .Config.Healthcheck.Test == ["CMD", .Config.Entrypoint[0], "--healthcheck"]
      and .Config.ExposedPorts == {"8080/tcp": {}})' "${inspect}" >/dev/null || return 1
  jq -e '[.Results[] | select(.Class == "os-pkgs" and .Type == "debian") | .Packages[].Name]
    | sort == ["base-files","ca-certificates","media-types","netbase","tzdata","tzdata-legacy"]' \
    "${reports}/${service}.image-vulnerabilities.json" >/dev/null || return 1
  entrypoint="$(jq -er '.[0].Config.Entrypoint[0]' "${inspect}")" || return 1
  CONTAINER_TO_CLEAN="$(docker create "${image}")" || return 1
  docker export "${CONTAINER_TO_CLEAN}" | python3 scripts/audit_image_files.py "${entrypoint}" \
    >"${reports}/${service}.filesystem-audit.json" || return 1
  cleanup_docker_container
}

cleanup_docker_container() {
  docker rm "${CONTAINER_TO_CLEAN}" >/dev/null || return 1
  CONTAINER_TO_CLEAN=''
}

tag_docker_images() {
  local work="$1" tag="$2" service
  for service in backend frontend; do
    docker tag "$(cat "${work}/${service}.id")" "blog-${service}:${tag}"
  done
}
