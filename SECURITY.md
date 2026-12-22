# Reporting a vulnerability

Please do not open a public issue. To report a security vulnerability in this
project, follow the instructions in
[CMTA/CMTAT/SECURITY.md](https://github.com/CMTA/CMTAT/blob/master/SECURITY.md).
Include the affected contract and function and, if you can, a test that shows
the problem.

A fix to a deployed token reaches it only when its upgrade authority upgrades it.
The other seven contracts (the snapshot engine, the rule engine, both rules, the
document registry, the distribution vault and `p55-adapter`) cannot be
upgraded, so a fix there ships as a new release that has to be deployed and
connected again.
