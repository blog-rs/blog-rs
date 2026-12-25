package trivy

import rego.v1

# The separate image vulnerability report records and annotates all severities.
# Only avoid a second failure on the same LOW/MEDIUM findings in the CIS run.
default ignore := false

ignore if {
    input.VulnerabilityID != ""
    input.Severity in {"LOW", "MEDIUM"}
}
