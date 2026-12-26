#!/usr/bin/env bash
set -euo pipefail
# Refuse accidental execution on the host. This script runs only in the test image.
test -f /run/.containerenv && test -f /opt/erp/plugin.json && id fixture >/dev/null || exit 2
umask 077
home=/home/browser
mkdir -p /run/sshd "$home/.ssh" /home/fixture/.ssh
# Test-only CA and server certificate, never shared with the host.
mkdir /tmp/erp
cd /tmp/erp
address=$(hostname -I | awk '{print $1}')
case "$address" in 10.*|172.*|192.168.*) ;; *) echo "expected a private address" >&2; exit 1;; esac
printf '%s erp.qa.internal\n' "$address" >>/etc/hosts
openssl req -new -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout ca.key -out ca.pem -subj /CN=CompanyFixtureCA -days 1 2>/dev/null
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout service.key -out cert.req -subj /CN=erp.qa.internal 2>/dev/null
printf 'subjectAltName=DNS:erp.qa.internal\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n' > extensions
openssl x509 -req -in cert.req -CA ca.pem -CAkey ca.key -CAcreateserial -out service.pem -days 1 -extfile extensions 2>/dev/null
for db in "$home/.pki/nssdb" "$home/.local/share/pki/nssdb"; do
    mkdir -p "$db"
    certutil -N --empty-password -d "sql:$db"
    certutil -A -d "sql:$db" -n "Company test CA" -t "C,," -i ca.pem
done
cp ca.pem /usr/local/share/ca-certificates/qa.crt
update-ca-certificates >/dev/null 2>&1
ssh-keygen -q -t ed25519 -N '' -f /tmp/erp/host
ssh-keygen -q -t ed25519 -N '' -f "$home/.ssh/id_ed25519"
cp "$home/.ssh/id_ed25519.pub" /home/fixture/.ssh/authorized_keys
(printf '[127.0.0.1]:19329 '; cat /tmp/erp/host.pub) >"$home/.ssh/known_hosts"
chmod 600 /home/fixture/.ssh/authorized_keys
chown -R browser:browser "$home/.ssh" "$home/.pki" "$home/.local"
mkdir /home/fixture/private.git
cp -R /opt/erp /home/fixture/private.git/team
cd /home/fixture/private.git
find team -name '*.json' -exec sed -i 's|https://erp.example.com|https://erp.qa.internal:19443|g' {} +
git init --initial-branch=main -q
git add team
git -c user.name=Test -c user.email=test@example.test commit -qm "company plugin"
git tag v1.0.0
chown -R fixture:fixture /home/fixture/
cat >/tmp/erp/sshd_config <<'CFG'
ListenAddress 127.0.0.1
Port 19329
HostKey /tmp/erp/host
PidFile /tmp/erp/sshd.pid
AllowUsers fixture
PasswordAuthentication no
PubkeyAuthentication yes
KbdInteractiveAuthentication no
PermitRootLogin no
DisableForwarding yes
PermitTTY no
ForceCommand /usr/bin/git-upload-pack /home/fixture/private.git
CFG
/usr/sbin/sshd -f /tmp/erp/sshd_config -E /tmp/erp/ssh-log
cd /tmp/erp
python3 -u - <<'PY' >/tmp/erp/web.log 2>&1 &
import ssl
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
class Handler(BaseHTTPRequestHandler):
    def log_message(self,*args): pass
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type","text/html;charset=utf-8")
        self.end_headers()
        self.wfile.write('''<!doctype html><meta charset="utf-8"><title>Company fixture</title>
        <table aria-label="주문 상세"><tr><th>주문번호</th><th>고객명</th><th>금액</th><th>주문상태</th></tr>
        <tr><td>Q-33</td><td>김예시</td><td>31000</td><td>접수</td></tr></table>'''.encode())
ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain('service.pem','service.key')
with ThreadingHTTPServer(('0.0.0.0',19443),Handler) as h:
    h.socket=ctx.wrap_socket(h.socket,server_side=True)
    h.serve_forever()
PY
echo 'PASS disposable company Git server with read-only SSH deploy key and HTTPS test CA'
