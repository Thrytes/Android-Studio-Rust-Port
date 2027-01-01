CREATE TABLE widgets (
    id INTEGER,
    name VARCHAR
);

INSERT INTO widgets VALUES (1, 'widget');

CREATE FUNCTION render_widget() RETURNS INTEGER
BEGIN
    RETURN 1;
END;
