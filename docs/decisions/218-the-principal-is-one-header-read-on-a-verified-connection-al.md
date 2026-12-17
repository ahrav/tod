# The principal is one header read on a verified connection alone
Area: Listener and gate

The front's integration sets `x-tod-principal` from its own request context (D4 of issue #209). On a verified
connection the gate requires exactly one header of that name, compared without regard to ASCII case, with one
value of 1 to 2,048 bytes of visible ASCII, 0x21 to 0x7E, and no comma. No header, two headers, or a value
outside those limits reads the one refusal, since a verified connection with no principal means that the front
authenticated no caller. A comma also joins two values of one name, so a session name that holds one is refused.
2,048 is the greatest length of a role's ARN in the platform's identity API
(https://docs.aws.amazon.com/IAM/latest/APIReference/API_Role.html). The host judges no form of the value.

The header is read on a verified connection alone, behind the connection's kind, the framing and the pair, so a
direct caller that sends it reads the refusal before the gate looks at it. The value enters the admission value,
`Admission::principal`, and nothing reads it in this increment; it reaches no log line, error value, health
field, record, spool entry or sink line (R17).
