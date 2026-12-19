#!/usr/bin/env python3
"""Initialize the blog through the frontend gateway under Docker Compose."""

import argparse
import getpass
import http.client
import json
import subprocess
import urllib.parse


def read_token(volume: str, image: str) -> str:
    """Read the one-time bootstrap token from a read-only volume."""
    result = subprocess.run(
        [
            "docker",
            "run",
            "--rm",
            "--user",
            "10001:10001",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges:true",
            "-v",
            f"{volume}:/run/blog:ro",
            image,
            "cat",
            "/run/blog/bootstrap-token",
        ],
        text=True,
        capture_output=True,
        check=True,
    )
    return result.stdout.strip()


def connect(base_url: str):
    """Connect to the gateway using the configured HTTP scheme."""
    parsed = urllib.parse.urlparse(base_url)
    if parsed.scheme == "https":
        return http.client.HTTPSConnection(parsed.netloc, timeout=30)
    if parsed.scheme == "http":
        return http.client.HTTPConnection(parsed.netloc, timeout=30)
    raise SystemExit(f"不支持的站点地址：{base_url}")


def setup(
    base_url: str, volume: str, username: str, email: str, image: str
) -> None:
    """Initialize the first administrator after checking the site state."""
    conn = connect(base_url)
    try:
        conn.request("GET", "/api/v1/setup")
        status = conn.getresponse()
        if status.status != 200:
            raise SystemExit(f"无法查询站点状态，HTTP {status.status}。")
        if json.load(status)["data"]["setup_completed"]:
            raise SystemExit("站点已初始化，无需重复执行。")
    finally:
        conn.close()

    password = getpass.getpass("管理员密码（至少 12 个字符）: ")
    if len(password) < 12 or password != getpass.getpass("再次输入密码: "):
        raise SystemExit("密码长度不足或两次输入不一致。")

    token = read_token(volume, image)
    conn = connect(base_url)
    try:
        conn.request(
            "POST",
            "/api/v1/setup",
            json.dumps(
                {
                    "username": username,
                    "email": email,
                    "password": password,
                    "token": token,
                }
            ),
            {
                "Content-Type": "application/json",
                "Origin": base_url.rstrip("/"),
                "Sec-Fetch-Site": "same-origin",
            },
        )
        response = conn.getresponse()
        if response.status != 201:
            raise SystemExit(
                f"初始化失败，HTTP {response.status}。"
                "请检查账号信息及令牌有效期。"
            )
        print("站点初始化成功。请通过前端管理后台登录并绑定两步验证。")
    finally:
        conn.close()


def main() -> None:
    """Parse arguments and run the interactive setup."""
    parser = argparse.ArgumentParser(
        description=(
            "通过前端网关完成 Docker Compose 首次站点初始化"
            "（后端无需对外开放端口）。"
        )
    )
    parser.add_argument("username", help="初始管理员用户名")
    parser.add_argument("email", help="初始管理员邮箱")
    parser.add_argument(
        "--url", default="http://127.0.0.1:4321", help="前端网关访问地址"
    )
    parser.add_argument(
        "--volume", default="blog_backend-run", help="后端持久化卷名称"
    )
    parser.add_argument(
        "--image", default="busybox:1.37.0", help="只读读取令牌的临时镜像"
    )
    try:
        args = parser.parse_args()
        setup(args.url, args.volume, args.username, args.email, args.image)
    except subprocess.CalledProcessError as error:
        raise SystemExit(error.stderr.strip() or str(error)) from None


if __name__ == "__main__":
    main()
