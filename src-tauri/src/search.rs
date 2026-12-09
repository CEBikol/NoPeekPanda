use crate::db::operations::ServiceSummary;

pub fn filter_services(services: Vec<ServiceSummary>, query: &str) -> Vec<ServiceSummary> {
    if query.trim().is_empty() {
        return services;
    }

    let mut matches: Vec<(i32, ServiceSummary)> = services
        .into_iter()
        .filter_map(|service| {
            fuzzy_score(query, &service.site)
                .into_iter()
                .chain(fuzzy_score(query, &service.login))
                .max()
                .map(|score| (score, service))
        })
        .collect();

    matches.sort_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| left.site.cmp(&right.site))
            .then_with(|| left.id.cmp(&right.id))
    });

    matches.into_iter().map(|(_, service)| service).collect()
}

fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let mut query_chars = query.trim().chars().flat_map(char::to_lowercase);
    let mut expected = query_chars.next()?;
    let mut score = 0;
    let mut previous_match = None;

    for (index, character) in candidate.chars().flat_map(char::to_lowercase).enumerate() {
        if character != expected {
            continue;
        }

        score += match previous_match {
            None => 30 - index.min(30) as i32,
            Some(previous) if previous + 1 == index => 12,
            Some(_) => 4,
        };
        previous_match = Some(index);
        if let Some(next) = query_chars.next() {
            expected = next;
        } else {
            return Some(score);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(id: i64, site: &str, login: &str) -> ServiceSummary {
        ServiceSummary {
            id,
            site: site.to_string(),
            login: login.to_string(),
        }
    }

    #[test]
    fn empty_query_preserves_original_order() {
        let services = vec![
            service(2, "second.example", "second"),
            service(1, "first.example", "first"),
        ];
        let result = filter_services(services, "  ");
        assert_eq!(
            result.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            [2, 1]
        );
    }

    #[test]
    fn search_is_case_insensitive_and_checks_login() {
        let services = vec![
            service(1, "example.com", "Administrator"),
            service(2, "other.example", "user"),
        ];
        let result = filter_services(services, "aDm");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, 1);
    }

    #[test]
    fn fuzzy_query_matches_ordered_subsequence() {
        let services = vec![service(1, "GitHub", "code"), service(2, "GitLab", "code")];
        let result = filter_services(services, "gthb");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].site, "GitHub");
    }

    #[test]
    fn rejects_out_of_order_characters() {
        let services = vec![service(1, "GitHub", "code")];
        assert!(filter_services(services, "hbg").is_empty());
    }

    #[test]
    fn ranks_close_matches_first_and_uses_deterministic_tiebreaks() {
        let services = vec![
            service(2, "GitLab", "code"),
            service(1, "GitHub", "code"),
            service(3, "example.com", "git"),
        ];
        let result = filter_services(services, "git");
        assert_eq!(
            result.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }

    #[test]
    fn supports_unicode_queries() {
        let services = vec![
            service(1, "Парольный менеджер", "пользователь"),
            service(2, "example.com", "user"),
        ];
        let result = filter_services(services, "ПАР");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, 1);
    }
}
