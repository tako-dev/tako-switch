#!/usr/bin/env python3
"""Shared DogeCloud server API client (HMAC-SHA1 auth, STS credentials, CDN refresh/query).

Follows official DogeCloud docs:
- Auth: https://docs.dogecloud.com/cdn/api-access-token
- Refresh add: POST /cdn/refresh/add.json (https://docs.dogecloud.com/cdn/api-refresh-add)
- Refresh query: GET /cdn/refresh/query.json?id=<task_id> (https://docs.dogecloud.com/cdn/api-refresh-query)
"""

from __future__ import annotations

from dataclasses import dataclass
import hashlib
import hmac
import json
import sys
import urllib.error
import urllib.parse
import urllib.request

DOGECLOUD_API_BASE = "https://api.dogecloud.com"
DOGE_REFRESH_ADD_PATH = "/cdn/refresh/add.json"
DOGE_REFRESH_QUERY_PATH = "/cdn/refresh/query.json"
DOGE_AUTH_ERR_CODES = frozenset({
    "ERROR_UNAUTHORIZED",
    "ERROR_AUTHORIZATION_FAILED",
    "ERROR_PERMISSION_DENIED",
})
DOGE_PERM_MSG_KEYWORDS = (
    "permission",
    "unauthorized",
    "forbidden",
    "access denied",
    "权限",
    "未授权",
    "无权",
    "不属于你",
)


@dataclass
class CdnRefreshResult:
    ok: bool
    urls: list[str]
    task_id: str | None = None
    count: int | None = None
    code: int | None = None
    err_code: str | None = None
    msg: str | None = None
    permission_issue: bool = False
    error: str | None = None


def is_doge_permission_error(
    code: int | None,
    err_code: str | None,
    msg: str | None,
) -> bool:
    if code in (401, 403):
        return True
    if err_code and err_code.strip().upper() in DOGE_AUTH_ERR_CODES:
        return True
    lower_msg = (msg or "").lower()
    return any(kw in lower_msg for kw in DOGE_PERM_MSG_KEYWORDS)


def dogecloud_api_request(
    access_key: str,
    secret_key: str,
    api_path: str,
    data: dict | None = None,
    *,
    json_mode: bool = True,
    timeout: float = 20.0,
    opener=urllib.request.urlopen,
) -> dict:
    """Call a DogeCloud server API endpoint using AccessKey/SecretKey HMAC-SHA1 signing."""
    if data is None:
        method = "GET"
        body = ""
        headers: dict[str, str] = {}
    else:
        method = "POST"
        if json_mode:
            body = json.dumps(data, separators=(",", ":"))
            content_type = "application/json"
        else:
            body = urllib.parse.urlencode(data)
            content_type = "application/x-www-form-urlencoded"
        headers = {"Content-Type": content_type}
    sign_str = f"{api_path}\n{body}"
    sign = hmac.new(
        secret_key.encode("utf-8"),
        sign_str.encode("utf-8"),
        hashlib.sha1,
    ).hexdigest()
    headers["Authorization"] = f"TOKEN {access_key}:{sign}"
    req = urllib.request.Request(
        f"{DOGECLOUD_API_BASE}{api_path}",
        data=body.encode("utf-8") if method == "POST" else None,
        headers=headers,
        method=method,
    )
    with opener(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def refresh_dogecloud_cdn_urls(
    access_key: str,
    secret_key: str,
    urls: list[str],
    *,
    rtype: str = "url",
    timeout: float = 20.0,
    opener=urllib.request.urlopen,
) -> CdnRefreshResult:
    """Submit a DogeCloud CDN URL refresh task via POST /cdn/refresh/add.json."""
    clean_urls = [u.strip() for u in urls if u and u.strip()]
    if not clean_urls:
        raise ValueError("refresh_dogecloud_cdn_urls requires at least one non-empty URL")

    try:
        payload = dogecloud_api_request(
            access_key,
            secret_key,
            DOGE_REFRESH_ADD_PATH,
            {
                "rtype": rtype,
                "urls": json.dumps(clean_urls, separators=(",", ":")),
            },
            json_mode=False,
            timeout=timeout,
            opener=opener,
        )
    except urllib.error.HTTPError as exc:
        body_preview = ""
        try:
            body_preview = exc.read(512).decode("utf-8", errors="replace").strip()
        except Exception:
            body_preview = ""
        err_code: str | None = None
        msg: str | None = str(exc.reason)
        if body_preview:
            try:
                err_payload = json.loads(body_preview)
                if isinstance(err_payload, dict):
                    err_code = str(err_payload.get("err_code") or "").strip() or None
                    parsed_msg = str(err_payload.get("msg") or "").strip()
                    if parsed_msg:
                        msg = parsed_msg
            except Exception:
                pass
        perm = is_doge_permission_error(exc.code, err_code, f"{msg or ''} {body_preview}")
        hint = (
            " Check DOGE_ACCESS_KEY/DOGE_SECRET_KEY CDN refresh permissions in DogeCloud console."
            if perm
            else ""
        )
        detail = f" ({body_preview})" if body_preview else ""
        return CdnRefreshResult(
            ok=False,
            urls=clean_urls,
            code=exc.code,
            err_code=err_code,
            msg=msg,
            permission_issue=perm,
            error=f"DogeCloud CDN refresh HTTP {exc.code}{detail}.{hint}".strip(),
        )
    except Exception as exc:
        return CdnRefreshResult(
            ok=False,
            urls=clean_urls,
            error=f"DogeCloud CDN refresh request failed for {', '.join(clean_urls)}: {exc}",
        )

    code = payload.get("code")
    err_code = str(payload.get("err_code") or "").strip() or None
    msg = str(payload.get("msg") or "").strip() or None
    if code == 200:
        data = payload.get("data") or {}
        task_id = str(data.get("task_id") or "").strip() or None
        raw_count = data.get("count")
        count = int(raw_count) if isinstance(raw_count, int) else None
        return CdnRefreshResult(
            ok=True,
            urls=clean_urls,
            task_id=task_id,
            count=count,
            code=200,
            msg=msg or "OK",
        )

    perm = is_doge_permission_error(code if isinstance(code, int) else None, err_code, msg)
    err_parts = [f"code={code}"]
    if err_code:
        err_parts.append(f"err_code={err_code}")
    if msg:
        err_parts.append(f"msg={msg}")
    summary = ", ".join(err_parts)
    if perm:
        diag = (
            f"DogeCloud CDN refresh denied ({summary}) for {', '.join(clean_urls)}. "
            "DOGE_ACCESS_KEY/DOGE_SECRET_KEY likely lacks DogeCloud CDN refresh permission "
            "or the acceleration domain is outside this key's scope; grant CDN refresh permission "
            "so bare latest.json does not serve stale cached releases."
        )
    else:
        diag = f"DogeCloud CDN refresh failed ({summary}) for {', '.join(clean_urls)}."
    return CdnRefreshResult(
        ok=False,
        urls=clean_urls,
        code=code if isinstance(code, int) else None,
        err_code=err_code,
        msg=msg,
        permission_issue=perm,
        error=diag,
    )


def query_dogecloud_refresh_task(
    access_key: str,
    secret_key: str,
    task_id: str,
    *,
    timeout: float = 20.0,
    opener=urllib.request.urlopen,
) -> dict | None:
    """Query DogeCloud CDN refresh task progress via GET /cdn/refresh/query.json?id=<task_id>."""
    if not task_id or not task_id.strip():
        return None
    api_path = f"{DOGE_REFRESH_QUERY_PATH}?id={urllib.parse.quote(task_id.strip(), safe='')}"
    try:
        payload = dogecloud_api_request(
            access_key,
            secret_key,
            api_path,
            None,
            timeout=timeout,
            opener=opener,
        )
    except Exception as exc:
        print(f"[cdn-refresh] query task {task_id} failed: {exc}", file=sys.stderr)
        return None
    if payload.get("code") != 200:
        print(
            f"[cdn-refresh] query task {task_id} returned code={payload.get('code')} "
            f"err_code={payload.get('err_code')} msg={payload.get('msg')}",
            file=sys.stderr,
        )
        return None
    tasks = (payload.get("data") or {}).get("tasks") or []
    return tasks[0] if tasks else None
