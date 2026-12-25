# Test certificates of `sim_tls.rs`

`ca.pem` is a throwaway local certificate authority and `leaf-chain.pem` a
server certificate it signed (the leaf first, then the authority), standing
for a companion proxy that terminates the simulator's TLS. The extra-anchor tests
read them; they carry no secret: both private keys were
discarded as soon as the certificates were signed, so nothing can sign with
this authority again.

| File | Subject | Valid |
| --- | --- | --- |
| `ca.pem` | `O=Aurora test, CN=Aurora test local proxy CA`, self-signed, basicConstraints `CA:TRUE` (critical), keyUsage `keyCertSign, cRLSign` (critical) | 2026-11-01 to 2036-11-01 |
| `leaf-chain.pem`, first block | `CN=simhost-0a1b2c3d4e5f60718.agni.secondlife.io`, the same name as a DNS subject alternative name, `CA:FALSE`, keyUsage `digitalSignature, keyEncipherment`, extended key usage `serverAuth` | 2026-11-01 to 2027-11-01 |

SHA-256 of `ca.pem`:
`E6:6C:3E:42:A7:81:1A:64:57:22:06:98:B1:16:2B:2B:AC:89:4B:82:26:FA:27:16:97:FF:9D:9B:0A:8C:77:4F`
(`openssl x509 -in ca.pem -noout -fingerprint -sha256`).

The tests check the chain at a fixed time inside the leaf's validity
(2027-01-01), so the leaf expiring in 2027 breaks nothing.

## How they were made

RSA 2048 and SHA-256, OpenSSL 3.2.2, in an empty scratch folder. `openssl ca`
takes a fixed start and end date, which `openssl req -x509 -days` cannot.

```sh
cat > openssl.cnf <<'CNF'
[ ca ]
default_ca = CA_default

[ CA_default ]
dir               = .
database          = ./index.txt
new_certs_dir     = .
serial            = ./serial
default_md        = sha256
policy            = policy_any
copy_extensions   = none
unique_subject    = no

[ policy_any ]
commonName        = supplied
organizationName  = optional

[ req ]
distinguished_name = dn
prompt             = no

[ dn ]
O  = Aurora test
CN = Aurora test local proxy CA

[ v3_ca ]
basicConstraints = critical,CA:TRUE
keyUsage         = critical,keyCertSign,cRLSign
subjectKeyIdentifier = hash

[ v3_leaf ]
basicConstraints = critical,CA:FALSE
keyUsage         = critical,digitalSignature,keyEncipherment
extendedKeyUsage = serverAuth
subjectAltName   = DNS:simhost-0a1b2c3d4e5f60718.agni.secondlife.io
authorityKeyIdentifier = keyid
CNF
: > index.txt; echo 01 > serial

# the authority
openssl genrsa -out ca.key 2048
openssl req -new -key ca.key -config openssl.cnf -out ca.csr
openssl ca -batch -config openssl.cnf -selfsign -keyfile ca.key -in ca.csr \
  -extensions v3_ca -startdate 20261101000000Z -enddate 20361101000000Z \
  -notext -out ca.pem

# the server certificate
openssl genrsa -out leaf.key 2048
openssl req -new -key leaf.key \
  -subj "/CN=simhost-0a1b2c3d4e5f60718.agni.secondlife.io" -out leaf.csr
openssl ca -batch -config openssl.cnf -cert ca.pem -keyfile ca.key -in leaf.csr \
  -extensions v3_leaf -startdate 20261101000000Z -enddate 20271101000000Z \
  -notext -out leaf.pem

cat leaf.pem ca.pem > leaf-chain.pem
rm ca.key leaf.key        # discarded: nothing is ever signed with them again
```

Do not reuse this authority outside the tests. To renew the fixtures, repeat
the commands with new keys, then update the dates above, the fingerprint here
and in `sim_tls.rs`, and the fixed time of the tests (`fixture_now`). The two
times of `extra_anchor_chain_failures_keep_their_own_error` do not follow
`fixture_now`: keep one after the new leaf's end and the other before its
start.
