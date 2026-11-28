# DeepSeek search credentials

The composition root supplies ordered `CredentialSource` implementations that resolve an endpoint together with its authorized headers. A source can decline, report a typed configuration error, or release an authorization with a revocation token. HTTP 401 notifies the source that released the credential. The provider never retries with another credential after dispatch and never follows redirects.

The auxiliary Messages provider uses the same transport. Its composition root can supply a request recorder that receives the request before dispatch, without authorization headers.
