# tlog

tlog tracks time spent on projects and can associate projects with issues in an external issue tracker.

## Language

**Project**:
A named unit of work whose time can be tracked and associated with an issue.

**Issue tracker**:
An external service used to look up issue details when creating a **Project**.

**Issue ID prefix**:
Optional leading text added to an issue identifier before looking it up in the configured **Issue tracker**.
_Avoid_: Issue prefix

**Opener**:
A named external destination used to open a **Project**. Its name identifies the destination in application actions.
